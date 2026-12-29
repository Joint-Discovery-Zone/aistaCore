//! Task bootstrap, lifecycle termination, wait-cycle rejection, kill,
//! user logging, and scheduling policy/priority controls.

use super::*;
use crate::arch::{self, ConsoleGuard};
use crate::memory::*;
use aista_abi::*;
use core::ptr::addr_of_mut;
use core::sync::atomic::Ordering;

pub unsafe fn finish_task_locked(idx: usize, status: u64, kind: FinishKind) {
    if idx >= MAX_TASKS {
        return;
    }
    let state = (*task_ptr(idx)).state;
    if state == TaskState::Unused || state == TaskState::Dead {
        return;
    }
    match state {
        TaskState::BlockedSend { ep } => {
            let e = ep as usize;
            wq_remove(addr_of_mut!((*endpoint_ptr(e)).send_q), idx);
            let pending = (*task_ptr(idx)).wait_msg;
            release_message_locked(&pending);
            obj_ref_dec(KIND_ENDPOINT, e);
        }
        TaskState::BlockedRecv { ep, .. } => {
            let e = ep as usize;
            wq_remove(addr_of_mut!((*endpoint_ptr(e)).recv_q), idx);
            obj_ref_dec(KIND_ENDPOINT, e);
        }
        TaskState::BlockedNotify { notif, .. } => {
            let n = notif as usize;
            wq_remove(addr_of_mut!((*notification_ptr(n)).wait_q), idx);
            obj_ref_dec(KIND_NOTIFICATION, n);
        }
        TaskState::BlockedReply { reply, .. } => {
            // The call message / Reply capability still owns the object. Mark
            // this call cancelled so a later reply fails and cannot touch the
            // dead caller; object lifetime is released with those references.
            let r = &mut *reply_ptr(reply as usize);
            if r.used {
                r.cancelled = true;
                r.caller = NO_OBJ;
                r.caller_ptr = 0;
            }
        }
        _ => {}
    }

    {
        let t = &mut *task_ptr(idx);
        t.state = TaskState::Dead;
        t.exit_status = status;
        t.kill_pending = false;
        t.wait_mask = 0;
        t.recv_reply_slot = NO_OBJ;
        t.wait_next = NO_OBJ;
        t.wait_prev = NO_OBJ;
    }
    crate::sched_clear_task(idx, arch::current_hart());

    // Wake every task blocked in SYS_TASK_WAIT on this TCB.
    for w in 0..MAX_TASKS {
        let (tcb, ptr) = match (*task_ptr(w)).state {
            TaskState::BlockedWait { tcb, ptr } => (tcb as usize, ptr),
            _ => continue,
        };
        if tcb != idx {
            continue;
        }
        let data = status.to_ne_bytes();
        let ok = task_root(w)
            .map(|r| copy_to_user(r, ptr, &data).is_ok())
            .unwrap_or(false);
        if ok {
            (*task_ptr(w)).frame.regs[10] = 0;
            crate::sched_mark_ready(w, arch::current_hart());
        } else {
            let t = &mut *task_ptr(w);
            t.state = TaskState::Running;
            finish_task_locked(w, status_fault(ERR_FAULT as usize), FinishKind::Faulted);
        }
    }

    // Revoke every capability owned by the dying task.
    for s in 0..MAX_CAPS {
        if (*task_ptr(idx)).caps[s].valid {
            cap_remove_locked(idx, s);
        }
    }

    // Drop the TCB's private reference on its address space.
    let as_idx = (*task_ptr(idx)).as_idx;
    if as_idx != NO_OBJ {
        (*task_ptr(idx)).as_idx = NO_OBJ;
        let a = &mut *as_ptr(as_idx as usize);
        if a.attached == 0 {
            panic!("task detach without attached address space");
        }
        a.attached -= 1;
        obj_ref_dec(KIND_AS, as_idx as usize);
    }

    match kind {
        FinishKind::Exited => {
            STATS_EXITED += 1;
            if status & 0xffff_ffff != 0 {
                STATS_BAD += 1;
            }
        }
        FinishKind::Faulted => STATS_FAULTED += 1,
        FinishKind::Killed => STATS_KILLED += 1,
    }

    // Release the scheduler reference. If the parent still holds a TCB cap,
    // the Dead TCB remains as a zombie until the parent deletes that cap.
    obj_ref_dec(KIND_TASK, idx);
}

/// Bootstrap TCB (slot 0) with the full-authority root capability at slot 0.
pub unsafe fn install_bootstrap_task(as_idx: usize, entry: usize, sp: usize) -> Option<usize> {
    {
        let a = &mut *as_ptr(as_idx);
        if a.attached >= MAX_TASKS as u16 {
            return None;
        }
        a.attached += 1;
    }
    let t = &mut *task_ptr(0);
    let gen = next_gen16(t.gen);
    *t = EMPTY_TASK;
    t.gen = gen;
    t.refs = 1;
    t.state = TaskState::Running;
    // Boot policy owns CPU 0 and default policy is round-robin. Under the
    // opt-in fixed-priority policy, keep policy setup in the bootstrap task
    // from being preempted by tasks it has not configured yet.
    t.priority = 7;
    t.as_idx = as_idx as u16;
    t.frame.sstatus = 1 << 5; // SPIE=1: U-mode runs with interrupts enabled
    t.frame.sepc = entry;
    t.frame.regs[2] = sp;
    let slot = cap_alloc_locked(
        0,
        KIND_AUTHORITY,
        0,
        AUTHORITY_GEN,
        RIGHT_AUTH_ALL as u32,
        NO_PARENT,
        false,
    );
    if slot != encode_handle(0, 1) {
        return None;
    }
    Some(0)
}

pub(crate) unsafe fn sys_log(cur: usize, ptr: usize, len: usize) -> isize {
    if len > 512 {
        return ERR_INVAL;
    }
    let Some(root) = task_root(cur) else {
        return ERR_FAULT;
    };
    let mut buf = [0u8; 512];
    if copy_from_user(root, ptr, &mut buf[..len]).is_err() {
        return ERR_FAULT;
    }
    arch::log(&buf[..len]);
    0
}

pub(crate) unsafe fn sys_exit(cur: usize, code: usize) -> isize {
    {
        let g = ConsoleGuard::acquire();
        g.write_bytes(b"aista: exit task=");
        g.write_dec(cur as u64);
        g.write_bytes(b" code=");
        g.write_dec(code as u64);
        g.write_bytes(b"\n");
    }
    finish_task_locked(cur, status_exit(code), FinishKind::Exited);
    0
}

pub(crate) unsafe fn sys_yield(cur: usize) -> isize {
    if (*task_ptr(cur)).state == TaskState::Running {
        crate::sched_mark_ready(cur, arch::current_hart());
    }
    0
}

pub(crate) unsafe fn sys_task_create(
    cur: usize,
    auth_handle: usize,
    as_handle: usize,
    entry: usize,
    sp: usize,
    arg: usize,
) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_TASK as u32) {
        return e;
    }
    let as_cap = match lookup_rights(cur, as_handle, KIND_AS, RIGHT_MAP as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let as_idx = as_cap.idx as usize;
    {
        let a = &*as_ptr(as_idx);
        if a.attached >= MAX_TASKS as u16 {
            return ERR_NOMEM;
        }
        if translate_user_exec(a.root, entry).is_none() {
            return ERR_INVAL;
        }
        if sp & 0xf != 0 || sp < 8 || translate_user(a.root, sp - 8, true).is_none() {
            return ERR_INVAL;
        }
    }
    let mut free_slot = None;
    for i in 0..MAX_TASKS {
        if (*task_ptr(i)).state == TaskState::Unused {
            free_slot = Some(i);
            break;
        }
    }
    let Some(slot) = free_slot else {
        return ERR_NOMEM;
    };
    {
        let t = &*task_ptr(cur);
        if !(0..MAX_CAPS).any(|s| !t.caps[s].valid) {
            return ERR_NOMEM;
        }
    }
    let t = &mut *task_ptr(slot);
    let gen = next_gen16(t.gen);
    *t = EMPTY_TASK;
    for s in 0..MAX_CAPS {
        CAP_STAMPS[slot][s] = 0;
    }
    t.gen = gen;
    t.refs = 1; // scheduler reference
    t.state = TaskState::Created;
    t.as_idx = as_idx as u16;
    t.frame.sstatus = 1 << 5;
    t.frame.sepc = entry;
    t.frame.regs[2] = sp;
    t.frame.regs[10] = arg;
    (*as_ptr(as_idx)).attached += 1;
    obj_ref_inc(KIND_AS, as_idx);
    let handle = cap_alloc_locked(
        cur,
        KIND_TASK,
        slot,
        gen,
        (RIGHT_TCTL | RIGHT_GRANT) as u32,
        NO_PARENT,
        true,
    );
    if handle < 0 {
        let t = &mut *task_ptr(slot);
        t.state = TaskState::Unused;
        t.refs = 0;
        t.as_idx = NO_OBJ;
        (*as_ptr(as_idx)).attached -= 1;
        obj_ref_dec(KIND_AS, as_idx);
        return ERR_NOMEM;
    }
    handle
}

pub(crate) unsafe fn sys_task_start(cur: usize, handle: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_TASK, RIGHT_TCTL as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let idx = cap.idx as usize;
    let state = (*task_ptr(idx)).state;
    match state {
        TaskState::Created => {
            crate::sched_mark_ready(idx, arch::current_hart());
            0
        }
        TaskState::Unused => ERR_BADF,
        _ => ERR_BUSY,
    }
}

pub(crate) unsafe fn sys_task_wait(cur: usize, handle: usize, ptr: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_TASK, RIGHT_TCTL as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let target = cap.idx as usize;
    if target == cur {
        return ERR_INVAL;
    }
    let mut cursor = target;
    for _ in 0..=MAX_TASKS {
        match (*task_ptr(cursor)).state {
            TaskState::BlockedWait { tcb, .. } => {
                cursor = tcb as usize;
                if cursor == cur {
                    return ERR_BUSY;
                }
                if cursor >= MAX_TASKS {
                    break;
                }
            }
            _ => break,
        }
    }
    let Some(root) = task_root(cur) else {
        return ERR_FAULT;
    };
    if !user_range_ok(root, ptr, 8, true) {
        return ERR_FAULT;
    }
    let (state, status) = {
        let t = &*task_ptr(target);
        (t.state, t.exit_status)
    };
    if state == TaskState::Dead {
        let data = status.to_ne_bytes();
        return if copy_to_user(root, ptr, &data).is_ok() {
            0
        } else {
            ERR_FAULT
        };
    }
    let t = &mut *task_ptr(cur);
    t.state = TaskState::BlockedWait {
        tcb: target as u16,
        ptr,
    };
    0
}

pub(crate) unsafe fn sys_task_kill(cur: usize, handle: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_TASK, RIGHT_TCTL as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let target = cap.idx as usize;
    if target == cur {
        return ERR_INVAL;
    }
    let state = (*task_ptr(target)).state;
    match state {
        TaskState::Unused => ERR_BADF,
        TaskState::Dead => 0,
        TaskState::Running => {
            (*task_ptr(target)).kill_pending = true;
            for h in 0..arch::MAX_HARTS {
                if crate::HART_CURRENT[h] == target {
                    arch::send_ipi(h);
                    break;
                }
            }
            0
        }
        _ => {
            {
                let g = ConsoleGuard::acquire();
                g.write_bytes(b"aista: kill task=");
                g.write_dec(target as u64);
                g.write_bytes(b"\n");
            }
            finish_task_locked(target, status_killed(), FinishKind::Killed);
            0
        }
    }
}

pub(crate) unsafe fn sys_sched_policy(cur: usize, auth_handle: usize, mode: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_TASK as u32) {
        return e;
    }
    if mode > crate::SCHED_FIXED_PRIORITY {
        return ERR_INVAL;
    }
    crate::SCHEDULER_POLICY.store(mode, Ordering::Relaxed);
    0
}

pub(crate) unsafe fn sys_task_priority(cur: usize, handle: usize, priority: usize) -> isize {
    if priority > 7 {
        return ERR_INVAL;
    }
    let cap = match lookup_rights(cur, handle, KIND_TASK, RIGHT_TCTL as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let t = &mut *task_ptr(cap.idx as usize);
    if matches!(t.state, TaskState::Unused | TaskState::Dead) {
        return ERR_BADF;
    }
    t.priority = priority as u8;
    0
}

pub(crate) unsafe fn sys_task_affinity(cur: usize, handle: usize, mask: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_TASK, RIGHT_TCTL as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let all_valid = (1usize << arch::MAX_HARTS) - 1;
    let online = crate::ONLINE_MASK.load(Ordering::Acquire);
    if mask != 0 && ((mask & !all_valid) != 0 || (mask & online) == 0) {
        return ERR_INVAL;
    }
    let target = cap.idx as usize;
    let t = &mut *task_ptr(target);
    if matches!(t.state, TaskState::Unused | TaskState::Dead) {
        return ERR_BADF;
    }
    t.affinity = mask as u8;
    let cur_hart = arch::current_hart();
    crate::sched_refresh_affinity(target, cur_hart);

    // If the target task is currently Running on a now-disallowed hart, force
    // immediate migration (self -> mark Ready to reschedule; remote -> send IPI).
    if t.state == TaskState::Running && mask != 0 {
        if target == cur {
            if !crate::task_allowed_on_hart(t.affinity, cur_hart) {
                crate::sched_mark_ready(cur, cur_hart);
            }
        } else {
            for h in 0..arch::MAX_HARTS {
                if crate::HART_CURRENT[h] == target && !crate::task_allowed_on_hart(t.affinity, h) {
                    arch::send_ipi(h);
                    break;
                }
            }
        }
    }
    0
}
