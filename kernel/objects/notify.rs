//! 64-bit masked notifications and PLIC hardware interrupt delegation.

use super::*;
use crate::arch::{self, ConsoleGuard};
use crate::memory::*;
use aista_abi::*;
use core::ptr::addr_of_mut;

pub unsafe fn handle_external_irq_locked(hart: usize) {
    let irq = arch::plic_claim(hart);
    if irq == 0 {
        return;
    }
    let mut found = None;
    for i in 0..MAX_NOTIFICATIONS {
        let n = &*notification_ptr(i);
        if n.used && n.irq != NO_IRQ && n.irq as usize == irq {
            found = Some(i);
            break;
        }
    }
    arch::plic_set_enable_all(irq, false);
    arch::plic_complete(hart, irq);
    if let Some(i) = found {
        notify_signal_locked(i, 1u64 << (irq & 63));
    } else {
        let g = ConsoleGuard::acquire();
        g.write_bytes(b"aista: unbound external irq=");
        g.write_dec(irq as u64);
        g.write_bytes(b"\n");
    }
}

/// True when a sleeping task is waiting for a notification bound to a PLIC
/// interrupt source. Such a system is asleep waiting on hardware, not deadlocked.
pub unsafe fn external_wake_possible_locked() -> bool {
    for i in 0..MAX_NOTIFICATIONS {
        let n = &*notification_ptr(i);
        if n.used && n.irq != NO_IRQ && n.wait_q.head != NO_OBJ {
            return true;
        }
    }
    false
}

pub(crate) unsafe fn notify_signal_locked(nidx: usize, bits: u64) {
    if bits == 0 {
        return;
    }
    (*notification_ptr(nidx)).word |= bits;
    loop {
        let word = (*notification_ptr(nidx)).word;
        let mut cursor = (*notification_ptr(nidx)).wait_q.head;
        let mut selected = NO_OBJ;
        while cursor != NO_OBJ {
            let t = &*task_ptr(cursor as usize);
            if t.wait_mask & word != 0 {
                selected = cursor;
                break;
            }
            cursor = t.wait_next;
        }
        if selected == NO_OBJ {
            break;
        }
        let w = selected as usize;
        let ptr = match (*task_ptr(w)).state {
            TaskState::BlockedNotify { ptr, .. } => ptr,
            _ => panic!("notif waiter with bad state"),
        };
        let matched = word & (*task_ptr(w)).wait_mask;
        let data = matched.to_ne_bytes();
        wq_remove(addr_of_mut!((*notification_ptr(nidx)).wait_q), w);
        (*task_ptr(w)).wait_mask = 0;
        let ok = task_root(w)
            .map(|r| copy_to_user(r, ptr, &data).is_ok())
            .unwrap_or(false);
        obj_ref_dec(KIND_NOTIFICATION, nidx);
        if ok {
            let t = &mut *task_ptr(w);
            t.state = TaskState::Ready;
            t.frame.regs[10] = 0;
            (*notification_ptr(nidx)).word &= !matched;
        } else {
            let t = &mut *task_ptr(w);
            t.state = TaskState::Running;
            finish_task_locked(w, status_fault(ERR_FAULT as usize), FinishKind::Faulted);
        }
    }
}

unsafe fn alloc_notification_object(irq: u16) -> Result<usize, isize> {
    let mut free = None;
    for i in 0..MAX_NOTIFICATIONS {
        if !(*notification_ptr(i)).used {
            free = Some(i);
            break;
        }
    }
    let Some(n) = free else {
        return Err(ERR_NOMEM);
    };
    let obj = &mut *notification_ptr(n);
    obj.used = true;
    obj.gen = next_gen16(obj.gen);
    obj.refs = 1;
    obj.word = 0;
    obj.wait_q = EMPTY_WAIT_QUEUE;
    obj.irq = irq;
    Ok(n)
}

pub(crate) unsafe fn sys_notify_create(cur: usize, auth_handle: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_IPC as u32) {
        return e;
    }
    let n = match alloc_notification_object(NO_IRQ) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let slot = cap_alloc_locked(
        cur,
        KIND_NOTIFICATION,
        n,
        (*notification_ptr(n)).gen,
        (RIGHT_NOTIFY | RIGHT_WAIT) as u32,
        NO_PARENT,
        false,
    );
    if slot < 0 {
        obj_ref_dec(KIND_NOTIFICATION, n);
    }
    slot
}

pub(crate) unsafe fn sys_notify_signal(cur: usize, handle: usize, bits: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_NOTIFICATION, RIGHT_NOTIFY as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    if bits == 0 {
        return ERR_INVAL;
    }
    notify_signal_locked(cap.idx as usize, bits as u64);
    0
}

pub(crate) unsafe fn sys_notify_wait(
    cur: usize,
    handle: usize,
    ptr: usize,
    mask: u64,
    flags: usize,
) -> isize {
    if mask == 0 || flags > 1 {
        return ERR_INVAL;
    }
    let cap = match lookup_rights(cur, handle, KIND_NOTIFICATION, RIGHT_WAIT as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(root) = task_root(cur) else {
        return ERR_FAULT;
    };
    if !user_range_ok(root, ptr, 8, true) {
        return ERR_FAULT;
    }
    let n = cap.idx as usize;
    let word = (*notification_ptr(n)).word & mask;
    if word != 0 {
        let data = word.to_ne_bytes();
        if copy_to_user(root, ptr, &data).is_err() {
            return ERR_FAULT;
        }
        (*notification_ptr(n)).word &= !word;
        return 0;
    }
    if flags == 1 {
        return ERR_AGAIN;
    }
    {
        let t = &mut *task_ptr(cur);
        t.state = TaskState::BlockedNotify {
            notif: n as u16,
            ptr,
        };
        t.wait_mask = mask;
    }
    wq_push(addr_of_mut!((*notification_ptr(n)).wait_q), cur);
    obj_ref_inc(KIND_NOTIFICATION, n);
    0
}

pub(crate) unsafe fn sys_irq_create(cur: usize, auth_handle: usize, irq: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_IRQ as u32) {
        return e;
    }
    if irq == 0 || irq > arch::PLIC_MAX_SOURCES {
        return ERR_INVAL;
    }
    for i in 0..MAX_NOTIFICATIONS {
        let n = &*notification_ptr(i);
        if n.used && n.irq != NO_IRQ && n.irq as usize == irq {
            return ERR_BUSY;
        }
    }
    let n = match alloc_notification_object(irq as u16) {
        Ok(v) => v,
        Err(e) => return e,
    };
    arch::plic_set_priority(irq, 1);
    arch::plic_set_enable_all(irq, true);
    let slot = cap_alloc_locked(
        cur,
        KIND_NOTIFICATION,
        n,
        (*notification_ptr(n)).gen,
        (RIGHT_NOTIFY | RIGHT_WAIT) as u32,
        NO_PARENT,
        false,
    );
    if slot < 0 {
        obj_ref_dec(KIND_NOTIFICATION, n);
    }
    slot
}

pub(crate) unsafe fn sys_notify_ack(cur: usize, handle: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_NOTIFICATION, RIGHT_WAIT as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let n = &*notification_ptr(cap.idx as usize);
    if n.irq == NO_IRQ {
        return ERR_INVAL;
    }
    arch::plic_set_enable_all(n.irq as usize, true);
    0
}
