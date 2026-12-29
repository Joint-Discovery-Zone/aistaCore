//! Kernel objects, capabilities, IPC, notifications, address spaces, and task lifecycle.
//!
//! Concurrency model:
//! - Structural/lifecycle mutations (create, destroy, revoke, grant, map/unmap,
//!   kill, exit, fault cleanup) hold `KERNEL_RW.write_lock(hart)`.
//! - Concurrent IPC/RPC/notification fastpaths hold `KERNEL_RW.read_lock(hart)`
//!   plus at most ONE per-object `TicketLock` (`EP_LOCKS[ep]`, `NOTIFY_LOCKS[n]`,
//!   or `REPLY_LOCKS[r]`), and `SCHED_LOCK` when updating ready/running masks.
#![allow(static_mut_refs)]

pub mod capability;
pub mod ipc;
pub mod notify;
pub mod space;
pub mod syscall;
pub mod task;
pub mod untyped;

pub(crate) use capability::*;
pub(crate) use ipc::*;
pub use notify::*;
pub use space::*;
pub use syscall::*;
pub use task::*;
pub(crate) use untyped::*;

use crate::arch::{self, TrapFrame, EMPTY_FRAME};
use crate::memory::*;
use crate::sync::TicketLock;
use core::ptr::addr_of_mut;
use core::sync::atomic::AtomicU64;

#[cfg(aista_fault_suite)]
pub(crate) static INJECT_FAULT_SITE: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);

/// Deterministic opt-in fault injection hook. Completely compiled out in
/// production kernels (`#[cfg(aista_fault_suite)]` only).
#[cfg(aista_fault_suite)]
pub(crate) fn take_injected_fault(site: usize) -> bool {
    INJECT_FAULT_SITE
        .compare_exchange(
            site,
            0,
            core::sync::atomic::Ordering::SeqCst,
            core::sync::atomic::Ordering::Relaxed,
        )
        .is_ok()
}

pub const MAX_TASKS: usize = 24;
pub const MAX_CAPS: usize = 64;
pub const MAX_ENDPOINTS: usize = 48;
pub const MAX_NOTIFICATIONS: usize = 48;
pub const MAX_AS: usize = 32;
pub const MAX_REPLIES: usize = 48;
pub const MAX_MMIO: usize = 16;
pub const MAX_UNTYPED: usize = 32;
pub const MSG_DEPTH: usize = 2;
pub const MAX_MSG_CAPS: usize = 2;
pub const NO_OBJ: u16 = u16::MAX;
pub const NO_IRQ: u16 = u16::MAX;

pub const KIND_AUTHORITY: u8 = 1;
pub const KIND_ENDPOINT: u8 = 2;
pub const KIND_NOTIFICATION: u8 = 3;
pub const KIND_AS: u8 = 4;
pub const KIND_TASK: u8 = 5;
pub const KIND_FRAME: u8 = 6;
pub const KIND_REPLY: u8 = 7;
pub const KIND_MMIO: u8 = 8;
pub const KIND_UNTYPED: u8 = 9;

pub const AUTHORITY_GEN: u16 = 1;

/// Outcome of a concurrent read-side fastpath syscall.
pub enum FastResult {
    /// Syscall finished on `cur` (still `Running`); write `sepc += 4` and `a0 = rc`.
    Return(isize),
    /// `cur` blocked (`sepc += 4` saved) and directly handed off this hart to `next`.
    Handoff(usize),
    /// `cur` blocked or yielded (`sepc += 4` saved) and detached from this hart.
    Reschedule,
    /// Rare/fault/lifecycle case: drop `read_lock` and dispatch under `write_lock`.
    Fallback,
}

#[derive(Clone, Copy)]
pub struct Cap {
    pub kind: u8,
    pub valid: bool,
    pub idx: u16,
    pub gen: u16,
    pub rights: u32,
    pub parent_task: u16,
    pub parent_slot: u16,
    pub parent_stamp: u32,
}

pub const EMPTY_CAP: Cap = Cap {
    kind: 0,
    valid: false,
    idx: 0,
    gen: 0,
    rights: 0,
    parent_task: NO_OBJ,
    parent_slot: 0,
    parent_stamp: 0,
};

pub(crate) const NO_PARENT: (u16, u16, u32) = (NO_OBJ, 0, 0);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TransferredCap {
    pub kind: u8,
    pub idx: u16,
    pub gen: u16,
    pub rights: u32,
}
pub const EMPTY_XFER: TransferredCap = TransferredCap {
    kind: 0,
    idx: 0,
    gen: 0,
    rights: 0,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Message {
    pub bytes: [u8; aista_abi::MESSAGE_SIZE],
    pub reply: u16,
    pub caps_count: u8,
    pub caps: [TransferredCap; MAX_MSG_CAPS],
}
pub const EMPTY_MSG: Message = Message {
    bytes: [0; aista_abi::MESSAGE_SIZE],
    reply: NO_OBJ,
    caps_count: 0,
    caps: [EMPTY_XFER; MAX_MSG_CAPS],
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Unused,
    Created,
    Ready,
    Running,
    BlockedSend { ep: u16 },
    BlockedRecv { ep: u16, ptr: usize },
    BlockedNotify { notif: u16, ptr: usize },
    BlockedWait { tcb: u16, ptr: usize },
    BlockedReply { reply: u16, ptr: usize },
    Dead,
}

#[derive(Clone, Copy)]
pub struct Task {
    pub gen: u16,
    pub refs: u16,
    pub state: TaskState,
    pub as_idx: u16,
    pub frame: TrapFrame,
    pub caps: [Cap; MAX_CAPS],
    pub wait_next: u16,
    pub wait_prev: u16,
    pub wait_msg: Message,
    pub exit_status: u64,
    pub kill_pending: bool,
    pub wait_mask: u64,
    pub recv_reply_slot: u16,
    pub priority: u8,
    pub affinity: u8,
}

pub const EMPTY_TASK: Task = Task {
    gen: 0,
    refs: 0,
    state: TaskState::Unused,
    as_idx: NO_OBJ,
    frame: EMPTY_FRAME,
    caps: [EMPTY_CAP; MAX_CAPS],
    wait_next: NO_OBJ,
    wait_prev: NO_OBJ,
    wait_msg: EMPTY_MSG,
    exit_status: 0,
    kill_pending: false,
    wait_mask: 0,
    recv_reply_slot: NO_OBJ,
    priority: 0,
    affinity: 0,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct WaitQueue {
    pub head: u16,
    pub tail: u16,
}
pub const EMPTY_WAIT_QUEUE: WaitQueue = WaitQueue {
    head: NO_OBJ,
    tail: NO_OBJ,
};

#[derive(Clone, Copy)]
pub struct Endpoint {
    pub used: bool,
    pub gen: u16,
    pub refs: u16,
    pub count: u8,
    pub msgs: [Message; MSG_DEPTH],
    pub send_q: WaitQueue,
    pub recv_q: WaitQueue,
    pub slab_ppn: u16,
}
pub const EMPTY_ENDPOINT: Endpoint = Endpoint {
    used: false,
    gen: 0,
    refs: 0,
    count: 0,
    msgs: [EMPTY_MSG; MSG_DEPTH],
    send_q: EMPTY_WAIT_QUEUE,
    recv_q: EMPTY_WAIT_QUEUE,
    slab_ppn: NO_OBJ,
};

#[derive(Clone, Copy)]
pub struct Notification {
    pub used: bool,
    pub gen: u16,
    pub refs: u16,
    pub word: u64,
    pub wait_q: WaitQueue,
    pub irq: u16,
    pub slab_ppn: u16,
}
pub const EMPTY_NOTIFICATION: Notification = Notification {
    used: false,
    gen: 0,
    refs: 0,
    word: 0,
    wait_q: EMPTY_WAIT_QUEUE,
    irq: NO_IRQ,
    slab_ppn: NO_OBJ,
};

#[derive(Clone, Copy)]
pub struct AddressSpace {
    pub used: bool,
    pub gen: u16,
    pub refs: u16,
    pub root: usize,
    pub attached: u16,
}
pub const EMPTY_AS: AddressSpace = AddressSpace {
    used: false,
    gen: 0,
    refs: 0,
    root: 0,
    attached: 0,
};

#[derive(Clone, Copy)]
pub struct Reply {
    pub used: bool,
    pub gen: u16,
    pub refs: u16,
    pub replied: bool,
    pub cancelled: bool,
    pub caller: u16,
    pub caller_ptr: usize,
}
pub const EMPTY_REPLY: Reply = Reply {
    used: false,
    gen: 0,
    refs: 0,
    replied: false,
    cancelled: false,
    caller: NO_OBJ,
    caller_ptr: 0,
};

#[derive(Clone, Copy)]
pub struct Mmio {
    pub used: bool,
    pub gen: u16,
    pub refs: u16,
    pub base: usize,
    pub pages: usize,
}
pub const EMPTY_MMIO: Mmio = Mmio {
    used: false,
    gen: 0,
    refs: 0,
    base: 0,
    pages: 0,
};

#[derive(Clone, Copy)]
pub struct Untyped {
    pub used: bool,
    pub gen: u16,
    pub refs: u16,
    pub base_ppn: u16,
    pub total_pages: u16,
    pub cursor: u16,
    pub ep_slab_ppn: u16,
    pub ep_slab_rem: u8,
    pub notif_slab_ppn: u16,
    pub notif_slab_rem: u8,
}
pub const EMPTY_UNTYPED: Untyped = Untyped {
    used: false,
    gen: 0,
    refs: 0,
    base_ppn: 0,
    total_pages: 0,
    cursor: 0,
    ep_slab_ppn: NO_OBJ,
    ep_slab_rem: 0,
    notif_slab_ppn: NO_OBJ,
    notif_slab_rem: 0,
};

pub static mut TASKS: [Task; MAX_TASKS] = [EMPTY_TASK; MAX_TASKS];
pub static mut ENDPOINTS: [Endpoint; MAX_ENDPOINTS] = [EMPTY_ENDPOINT; MAX_ENDPOINTS];
pub static mut NOTIFICATIONS: [Notification; MAX_NOTIFICATIONS] =
    [EMPTY_NOTIFICATION; MAX_NOTIFICATIONS];
pub static mut ADDRESS_SPACES: [AddressSpace; MAX_AS] = [EMPTY_AS; MAX_AS];
pub static mut REPLIES: [Reply; MAX_REPLIES] = [EMPTY_REPLY; MAX_REPLIES];
pub static mut MMIOS: [Mmio; MAX_MMIO] = [EMPTY_MMIO; MAX_MMIO];
pub static mut UNTYPEDS: [Untyped; MAX_UNTYPED] = [EMPTY_UNTYPED; MAX_UNTYPED];
pub static mut CAP_STAMPS: [[u32; MAX_CAPS]; MAX_TASKS] = [[0; MAX_CAPS]; MAX_TASKS];

/// Per-object locks used during concurrent read-side IPC/notification fastpaths.
const NEW_LOCK: TicketLock = TicketLock::new();
pub(crate) static EP_LOCKS: [TicketLock; MAX_ENDPOINTS] = [NEW_LOCK; MAX_ENDPOINTS];
pub(crate) static NOTIFY_LOCKS: [TicketLock; MAX_NOTIFICATIONS] = [NEW_LOCK; MAX_NOTIFICATIONS];
pub(crate) static REPLY_LOCKS: [TicketLock; MAX_REPLIES] = [NEW_LOCK; MAX_REPLIES];
/// Lock-free allocation bitmap for Reply slots (`MAX_REPLIES <= 64`).
pub(crate) static REPLY_USED_MASK: AtomicU64 = AtomicU64::new(0);

pub static mut STATS_EXITED: usize = 0;
pub static mut STATS_FAULTED: usize = 0;
pub static mut STATS_KILLED: usize = 0;
pub static mut STATS_BAD: usize = 0;

#[derive(Clone, Copy)]
pub enum FinishKind {
    Exited,
    Faulted,
    Killed,
}

#[inline]
pub(crate) fn next_gen16(g: u16) -> u16 {
    let n = g.wrapping_add(1);
    if n == 0 {
        1
    } else {
        n
    }
}

#[inline]
pub unsafe fn task_ptr(idx: usize) -> *mut Task {
    (addr_of_mut!(TASKS) as *mut Task).add(idx)
}
#[inline]
pub unsafe fn endpoint_ptr(idx: usize) -> *mut Endpoint {
    (addr_of_mut!(ENDPOINTS) as *mut Endpoint).add(idx)
}
#[inline]
pub unsafe fn notification_ptr(idx: usize) -> *mut Notification {
    (addr_of_mut!(NOTIFICATIONS) as *mut Notification).add(idx)
}
#[inline]
pub unsafe fn as_ptr(idx: usize) -> *mut AddressSpace {
    (addr_of_mut!(ADDRESS_SPACES) as *mut AddressSpace).add(idx)
}
#[inline]
pub unsafe fn reply_ptr(idx: usize) -> *mut Reply {
    (addr_of_mut!(REPLIES) as *mut Reply).add(idx)
}
#[inline]
pub unsafe fn mmio_ptr(idx: usize) -> *mut Mmio {
    (addr_of_mut!(MMIOS) as *mut Mmio).add(idx)
}
#[inline]
pub unsafe fn untyped_ptr(idx: usize) -> *mut Untyped {
    (addr_of_mut!(UNTYPEDS) as *mut Untyped).add(idx)
}

pub fn object_pools_static_bytes() -> usize {
    core::mem::size_of::<[Task; MAX_TASKS]>()
        + core::mem::size_of::<[Endpoint; MAX_ENDPOINTS]>()
        + core::mem::size_of::<[Notification; MAX_NOTIFICATIONS]>()
        + core::mem::size_of::<[AddressSpace; MAX_AS]>()
        + core::mem::size_of::<[Reply; MAX_REPLIES]>()
        + core::mem::size_of::<[Mmio; MAX_MMIO]>()
        + core::mem::size_of::<[Untyped; MAX_UNTYPED]>()
        + core::mem::size_of::<[[u32; MAX_CAPS]; MAX_TASKS]>()
}

#[inline]
pub unsafe fn task_root(idx: usize) -> Option<usize> {
    let ai = (*task_ptr(idx)).as_idx;
    if ai == NO_OBJ {
        return None;
    }
    let a = &*as_ptr(ai as usize);
    if a.used {
        Some(a.root)
    } else {
        None
    }
}

pub(crate) unsafe fn wq_push(q: *mut WaitQueue, task: usize) {
    let t = &mut *task_ptr(task);
    t.wait_next = NO_OBJ;
    t.wait_prev = (*q).tail;
    if (*q).tail == NO_OBJ {
        (*q).head = task as u16;
    } else {
        let tail = &mut *task_ptr((*q).tail as usize);
        tail.wait_next = task as u16;
    }
    (*q).tail = task as u16;
}

pub(crate) unsafe fn wq_pop(q: *mut WaitQueue) -> Option<usize> {
    let head = (*q).head;
    if head == NO_OBJ {
        return None;
    }
    let next = (*task_ptr(head as usize)).wait_next;
    (*q).head = next;
    if next == NO_OBJ {
        (*q).tail = NO_OBJ;
    } else {
        (*task_ptr(next as usize)).wait_prev = NO_OBJ;
    }
    let t = &mut *task_ptr(head as usize);
    t.wait_next = NO_OBJ;
    t.wait_prev = NO_OBJ;
    Some(head as usize)
}

pub(crate) unsafe fn wq_remove(q: *mut WaitQueue, task: usize) {
    let t = &mut *task_ptr(task);
    let prev = t.wait_prev;
    let next = t.wait_next;
    if (*q).head != task as u16 && prev == NO_OBJ {
        return;
    }
    if prev == NO_OBJ {
        (*q).head = next;
    } else {
        (*task_ptr(prev as usize)).wait_next = next;
    }
    if next == NO_OBJ {
        (*q).tail = prev;
    } else {
        (*task_ptr(next as usize)).wait_prev = prev;
    }
    t.wait_next = NO_OBJ;
    t.wait_prev = NO_OBJ;
}

pub unsafe fn obj_ref_inc(kind: u8, idx: usize) {
    match kind {
        KIND_AUTHORITY => {}
        KIND_ENDPOINT => {
            if idx >= MAX_ENDPOINTS || !(*endpoint_ptr(idx)).used {
                panic!("endpoint ref_inc on free object");
            }
            (*endpoint_ptr(idx)).refs = (*endpoint_ptr(idx)).refs.checked_add(1).expect("ep refs");
        }
        KIND_NOTIFICATION => {
            if idx >= MAX_NOTIFICATIONS || !(*notification_ptr(idx)).used {
                panic!("notif ref_inc on free object");
            }
            (*notification_ptr(idx)).refs = (*notification_ptr(idx))
                .refs
                .checked_add(1)
                .expect("notif refs");
        }
        KIND_AS => {
            if idx >= MAX_AS || !(*as_ptr(idx)).used {
                panic!("as ref_inc on free object");
            }
            (*as_ptr(idx)).refs = (*as_ptr(idx)).refs.checked_add(1).expect("as refs");
        }
        KIND_TASK => {
            if idx >= MAX_TASKS || (*task_ptr(idx)).state == TaskState::Unused {
                panic!("task ref_inc on free TCB");
            }
            (*task_ptr(idx)).refs = (*task_ptr(idx)).refs.checked_add(1).expect("task refs");
        }
        KIND_FRAME => frame_ref_inc(idx),
        KIND_REPLY => {
            if idx >= MAX_REPLIES || !(*reply_ptr(idx)).used {
                panic!("reply ref_inc on free object");
            }
            (*reply_ptr(idx)).refs = (*reply_ptr(idx))
                .refs
                .checked_add(1)
                .expect("reply refs");
        }
        KIND_MMIO => {
            if idx >= MAX_MMIO || !(*mmio_ptr(idx)).used {
                panic!("mmio ref_inc on free object");
            }
            (*mmio_ptr(idx)).refs = (*mmio_ptr(idx)).refs.checked_add(1).expect("mmio refs");
        }
        KIND_UNTYPED => {
            if idx >= MAX_UNTYPED || !(*untyped_ptr(idx)).used {
                panic!("untyped ref_inc on free object");
            }
            (*untyped_ptr(idx)).refs = (*untyped_ptr(idx))
                .refs
                .checked_add(1)
                .expect("untyped refs");
        }
        _ => panic!("obj_ref_inc: bad kind"),
    }
}

pub unsafe fn obj_ref_dec(kind: u8, idx: usize) {
    match kind {
        KIND_AUTHORITY => {}
        KIND_ENDPOINT => {
            let ep = &mut *endpoint_ptr(idx);
            if !ep.used || ep.refs == 0 {
                panic!("endpoint ref_dec underflow");
            }
            ep.refs -= 1;
            if ep.refs == 0 {
                if ep.send_q.head != NO_OBJ || ep.recv_q.head != NO_OBJ {
                    panic!("endpoint finalized with waiters");
                }
                for i in 0..(ep.count as usize) {
                    release_message_locked(&ep.msgs[i]);
                }
                let slab = ep.slab_ppn;
                ep.used = false;
                ep.gen = next_gen16(ep.gen);
                ep.count = 0;
                ep.slab_ppn = NO_OBJ;
                if slab != NO_OBJ {
                    slab_ref_dec(slab as usize);
                }
            }
        }
        KIND_NOTIFICATION => {
            let n = &mut *notification_ptr(idx);
            if !n.used || n.refs == 0 {
                panic!("notif ref_dec underflow");
            }
            n.refs -= 1;
            if n.refs == 0 {
                if n.wait_q.head != NO_OBJ {
                    panic!("notification finalized with waiters");
                }
                let irq = n.irq;
                let slab = n.slab_ppn;
                n.used = false;
                n.gen = next_gen16(n.gen);
                n.word = 0;
                n.irq = NO_IRQ;
                n.slab_ppn = NO_OBJ;
                if irq != NO_IRQ {
                    arch::plic_set_enable_all(irq as usize, false);
                }
                if slab != NO_OBJ {
                    slab_ref_dec(slab as usize);
                }
            }
        }
        KIND_AS => {
            let a = &mut *as_ptr(idx);
            if !a.used || a.refs == 0 {
                panic!("as ref_dec underflow");
            }
            a.refs -= 1;
            if a.refs == 0 {
                if a.attached != 0 {
                    panic!("address space finalized while attached");
                }
                let root = a.root;
                a.used = false;
                a.gen = next_gen16(a.gen);
                a.root = 0;
                if root != 0 {
                    if current_satp_root() == root {
                        switch_address_space(kernel_root());
                    }
                    crate::tlb_shootdown_locked(arch::current_hart());
                    destroy_address_space(root);
                }
            }
        }
        KIND_TASK => {
            let t = &mut *task_ptr(idx);
            if t.refs == 0 {
                panic!("task ref_dec underflow");
            }
            t.refs -= 1;
            if t.refs == 0 {
                if t.state != TaskState::Dead && t.state != TaskState::Unused {
                    panic!("task finalized before death");
                }
                t.state = TaskState::Unused;
                t.gen = next_gen16(t.gen);
                t.caps = [EMPTY_CAP; MAX_CAPS];
                t.as_idx = NO_OBJ;
                t.kill_pending = false;
                t.wait_next = NO_OBJ;
                t.wait_prev = NO_OBJ;
                t.affinity = 0;
                t.priority = 0;
            }
        }
        KIND_FRAME => frame_ref_dec(idx),
        KIND_REPLY => {
            if idx >= MAX_REPLIES || !(*reply_ptr(idx)).used || (*reply_ptr(idx)).refs == 0 {
                panic!("reply ref_dec underflow");
            }
            (*reply_ptr(idx)).refs -= 1;
            if (*reply_ptr(idx)).refs == 0 {
                reply_finalize(idx);
            }
        }
        KIND_MMIO => {
            let m = &mut *mmio_ptr(idx);
            if !m.used || m.refs == 0 {
                panic!("mmio ref_dec underflow");
            }
            m.refs -= 1;
            if m.refs == 0 {
                *m = EMPTY_MMIO;
            }
        }
        KIND_UNTYPED => {
            let u = &mut *untyped_ptr(idx);
            if !u.used || u.refs == 0 {
                panic!("untyped ref_dec underflow");
            }
            u.refs -= 1;
            if u.refs == 0 {
                finalize_untyped_locked(idx);
            }
        }
        _ => panic!("obj_ref_dec: bad kind"),
    }
}

pub fn object_alive(cap: &Cap) -> bool {
    unsafe {
        match cap.kind {
            KIND_AUTHORITY => cap.idx == 0 && cap.gen == AUTHORITY_GEN,
            KIND_ENDPOINT => {
                let i = cap.idx as usize;
                i < MAX_ENDPOINTS && (*endpoint_ptr(i)).used && (*endpoint_ptr(i)).gen == cap.gen
            }
            KIND_NOTIFICATION => {
                let i = cap.idx as usize;
                i < MAX_NOTIFICATIONS
                    && (*notification_ptr(i)).used
                    && (*notification_ptr(i)).gen == cap.gen
            }
            KIND_AS => {
                let i = cap.idx as usize;
                i < MAX_AS && (*as_ptr(i)).used && (*as_ptr(i)).gen == cap.gen
            }
            KIND_TASK => {
                let i = cap.idx as usize;
                i < MAX_TASKS
                    && (*task_ptr(i)).state != TaskState::Unused
                    && (*task_ptr(i)).gen == cap.gen
            }
            KIND_FRAME => {
                let i = cap.idx as usize;
                i < ARENA_PAGES && PAGE_USED[i] && PAGE_IS_FRAME[i] && PAGE_GEN[i] == cap.gen
            }
            KIND_REPLY => {
                let i = cap.idx as usize;
                i < MAX_REPLIES && (*reply_ptr(i)).used && (*reply_ptr(i)).gen == cap.gen
            }
            KIND_MMIO => {
                let i = cap.idx as usize;
                i < MAX_MMIO && (*mmio_ptr(i)).used && (*mmio_ptr(i)).gen == cap.gen
            }
            KIND_UNTYPED => {
                let i = cap.idx as usize;
                i < MAX_UNTYPED && (*untyped_ptr(i)).used && (*untyped_ptr(i)).gen == cap.gen
            }
            _ => false,
        }
    }
}
