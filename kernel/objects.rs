//! Kernel objects, capabilities, IPC and task lifecycle.
//!
//! Everything here runs with KERNEL_LOCK held by the calling hart (syscalls,
//! traps or bootstrap). Objects are held in bounded reusable pools; generation
//! counters make stale capability handles fail closed. Frame and address-space
//! memory is reference counted and returned to the allocator.
#![allow(static_mut_refs)]

use crate::*;
use aista_abi::*;
use core::ptr::{addr_of_mut, read_volatile, write_volatile};
#[cfg(aista_fault_suite)]
static INJECT_USER_COPY: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
#[cfg(aista_fault_suite)]
unsafe fn injected_copy_fault() -> bool {
    INJECT_USER_COPY.compare_exchange(1, 0, core::sync::atomic::Ordering::SeqCst, core::sync::atomic::Ordering::Relaxed).is_ok()
}

pub const MAX_TASKS: usize = 16;
pub const MAX_CAPS: usize = 64;
pub const MAX_ENDPOINTS: usize = 32;
pub const MAX_NOTIFICATIONS: usize = 32;
pub const MAX_AS: usize = 24;
pub const MSG_DEPTH: usize = 2;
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
pub const MAX_MMIO: usize = 16;

pub const AUTHORITY_GEN: u16 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrapFrame {
    /// x0..x31; x0 is a placeholder. x2 is user sp, x10..x17 are a0..a7.
    pub regs: [usize; 32],
    pub sepc: usize,
    pub sstatus: usize,
    pub scause: usize,
    pub stval: usize,
}

pub const EMPTY_FRAME: TrapFrame = TrapFrame {
    regs: [0; 32],
    sepc: 0,
    sstatus: 0,
    scause: 0,
    stval: 0,
};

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

const NO_PARENT: (u16, u16, u32) = (NO_OBJ, 0, 0);

/// Capability in transit. The message owns one object reference for each
/// entry; entries never appear in user-visible message bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TransferredCap {
    pub kind: u8,
    pub idx: u16,
    pub gen: u16,
    pub rights: u32,
}
pub const EMPTY_XFER: TransferredCap = TransferredCap { kind: 0, idx: 0, gen: 0, rights: 0 };
pub const MAX_MSG_CAPS: usize = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Message {
    pub bytes: [u8; MESSAGE_SIZE],
    /// Internal one-shot reply object carried only by SYS_CALL messages.
    pub reply: u16,
    pub caps_count: u8,
    pub caps: [TransferredCap; MAX_MSG_CAPS],
}
pub const EMPTY_MSG: Message = Message {
    bytes: [0; MESSAGE_SIZE],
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
    /// Bit mask used only while BlockedNotify. Signal consumes only the
    /// intersection of this mask with the notification's pending word.
    pub wait_mask: u64,
    /// Capability slot reserved by a receiver waiting via SYS_RECV_REPLY.
    pub recv_reply_slot: u16,
    /// Fixed-priority policy weight, 0..=7. Ignored by round-robin policy.
    pub priority: u8,
    /// Hart affinity bitmask. A task is only selected on a hart whose bit is
    /// set; reset to every hart whenever a TCB slot is reused.
    pub affinity: u8,
}

pub const AFFINITY_ALL: u8 = ((1 << crate::MAX_HARTS) - 1) as u8;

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
    affinity: AFFINITY_ALL,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct WaitQueue {
    pub head: u16,
    pub tail: u16,
}
pub const EMPTY_WAIT_QUEUE: WaitQueue = WaitQueue { head: NO_OBJ, tail: NO_OBJ };

#[derive(Clone, Copy)]
pub struct Endpoint {
    pub used: bool,
    pub gen: u16,
    pub refs: u16,
    pub count: u8,
    pub msgs: [Message; MSG_DEPTH],
    pub send_q: WaitQueue,
    pub recv_q: WaitQueue,
}
pub const EMPTY_ENDPOINT: Endpoint = Endpoint {
    used: false,
    gen: 0,
    refs: 0,
    count: 0,
    msgs: [EMPTY_MSG; MSG_DEPTH],
    send_q: EMPTY_WAIT_QUEUE,
    recv_q: EMPTY_WAIT_QUEUE,
};

#[derive(Clone, Copy)]
pub struct Notification {
    pub used: bool,
    pub gen: u16,
    pub refs: u16,
    pub word: u64,
    pub wait_q: WaitQueue,
    pub irq: u16,
}
pub const EMPTY_NOTIFICATION: Notification = Notification {
    used: false,
    gen: 0,
    refs: 0,
    word: 0,
    wait_q: EMPTY_WAIT_QUEUE,
    irq: NO_IRQ,
};

#[derive(Clone, Copy)]
pub struct AddressSpace {
    pub used: bool,
    pub gen: u16,
    pub refs: u16,
    pub root: usize,
    /// Number of live TCBs executing in this address space. Multiple tasks
    /// may share one tree; the last detach drops the final TCB reference.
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

pub static mut TASKS: [Task; MAX_TASKS] = [EMPTY_TASK; MAX_TASKS];
pub static mut ENDPOINTS: [Endpoint; MAX_ENDPOINTS] = [EMPTY_ENDPOINT; MAX_ENDPOINTS];
pub static mut NOTIFICATIONS: [Notification; MAX_NOTIFICATIONS] =
    [EMPTY_NOTIFICATION; MAX_NOTIFICATIONS];
pub static mut ADDRESS_SPACES: [AddressSpace; MAX_AS] = [EMPTY_AS; MAX_AS];
pub const MAX_REPLIES: usize = 32;
pub static mut REPLIES: [Reply; MAX_REPLIES] = [EMPTY_REPLY; MAX_REPLIES];
pub static mut MMIOS: [Mmio; MAX_MMIO] = [EMPTY_MMIO; MAX_MMIO];
pub static mut CAP_STAMPS: [[u32; MAX_CAPS]; MAX_TASKS] = [[0; MAX_CAPS]; MAX_TASKS];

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

fn next_gen16(g: u16) -> u16 {
    let n = g.wrapping_add(1);
    if n == 0 { 1 } else { n }
}

fn bump_stamp(t: usize, s: usize) -> u32 {
    unsafe {
        let n = CAP_STAMPS[t][s].wrapping_add(1);
        let n = if n == 0 { 1 } else { n };
        CAP_STAMPS[t][s] = n;
        n
    }
}

/// Last reference to a Reply object disappeared. If the call is still pending
/// and its caller is alive, make the failure observable instead of leaving the
/// caller blocked forever. Normal replies and caller cancellation already
/// detached `caller` before the final reference is dropped.
unsafe fn reply_finalize(idx: usize) {
    let r = &mut *reply_ptr(idx);
    let caller = r.caller;
    let wake_error = !r.replied && !r.cancelled && caller != NO_OBJ;
    r.used = false;
    r.refs = 0;
    r.replied = false;
    r.cancelled = false;
    r.caller = NO_OBJ;
    r.caller_ptr = 0;
    if wake_error && (caller as usize) < MAX_TASKS {
        let c = caller as usize;
        if let TaskState::BlockedReply { reply, .. } = (*task_ptr(c)).state {
            if reply as usize == idx && !(*task_ptr(c)).kill_pending {
                let t = &mut *task_ptr(c);
                t.state = TaskState::Ready;
                t.frame.regs[10] = ERR_NOENT as usize;
            }
        }
    }
}

pub unsafe fn task_ptr(idx: usize) -> *mut Task {
    (addr_of_mut!(TASKS) as *mut Task).add(idx)
}
pub unsafe fn endpoint_ptr(idx: usize) -> *mut Endpoint {
    (addr_of_mut!(ENDPOINTS) as *mut Endpoint).add(idx)
}
pub unsafe fn notification_ptr(idx: usize) -> *mut Notification {
    (addr_of_mut!(NOTIFICATIONS) as *mut Notification).add(idx)
}
pub unsafe fn as_ptr(idx: usize) -> *mut AddressSpace {
    (addr_of_mut!(ADDRESS_SPACES) as *mut AddressSpace).add(idx)
}
pub unsafe fn reply_ptr(idx: usize) -> *mut Reply {
    (addr_of_mut!(REPLIES) as *mut Reply).add(idx)
}
pub unsafe fn mmio_ptr(idx: usize) -> *mut Mmio {
    (addr_of_mut!(MMIOS) as *mut Mmio).add(idx)
}

/// Root page table of a live task's private address space.
pub unsafe fn task_root(idx: usize) -> Option<usize> {
    let ai = (*task_ptr(idx)).as_idx;
    if ai == NO_OBJ {
        return None;
    }
    let a = &*as_ptr(ai as usize);
    if a.used { Some(a.root) } else { None }
}

// ---------------------------------------------------------------------------
// Intrusive per-object wait queues (a task waits on at most one object).
// ---------------------------------------------------------------------------

unsafe fn wq_push(q: *mut WaitQueue, task: usize) {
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

unsafe fn wq_pop(q: *mut WaitQueue) -> Option<usize> {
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

unsafe fn wq_remove(q: *mut WaitQueue, task: usize) {
    let t = &mut *task_ptr(task);
    let prev = t.wait_prev;
    let next = t.wait_next;
    if (*q).head != task as u16 && prev == NO_OBJ {
        return; // not linked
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

// ---------------------------------------------------------------------------
// Object reference counting. Each live cap owns one reference. Tasks also
// have one scheduler reference; blocked waiters own a wait reference.
// ---------------------------------------------------------------------------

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
            (*notification_ptr(idx)).refs =
                (*notification_ptr(idx)).refs.checked_add(1).expect("notif refs");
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
            (*reply_ptr(idx)).refs = (*reply_ptr(idx)).refs.checked_add(1).expect("reply refs");
        }
        KIND_MMIO => {
            if idx >= MAX_MMIO || !(*mmio_ptr(idx)).used {
                panic!("mmio ref_inc on free object");
            }
            (*mmio_ptr(idx)).refs = (*mmio_ptr(idx)).refs.checked_add(1).expect("mmio refs");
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
                // Buffered calls own a reference to their Reply object. If the
                // endpoint can no longer deliver them (its last capability is
                // gone), release those references; a still-waiting caller is
                // woken with ERR_NOENT by reply_finalize().
                for i in 0..(ep.count as usize) {
                    release_message_locked(&ep.msgs[i]);
                }
                ep.used = false;
                ep.gen = next_gen16(ep.gen);
                ep.count = 0;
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
                n.used = false;
                n.gen = next_gen16(n.gen);
                n.word = 0;
                n.irq = NO_IRQ;
                if irq != NO_IRQ {
                    plic_set_enable_all(irq as usize, false);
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
                    // No capability or TCB references remain. Retire any
                    // remote TLB entry derived from this tree before pages and
                    // page-table nodes become reusable static-arena memory.
                    crate::tlb_shootdown_locked(crate::current_hart());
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
        _ => panic!("obj_ref_dec: bad kind"),
    }
}

fn object_alive(cap: &Cap) -> bool {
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
            _ => false,
        }
    }
}

/// Tagged handles keep the slot in bits 0..7 and the per-slot generation in
/// bits 16..47. Bit 63 stays clear, so valid handles are non-negative isize.
const HANDLE_SLOT_MASK: usize = 0xff;
const HANDLE_RESERVED_MASK: usize = 0xff00;
const HANDLE_TAG_SHIFT: usize = 16;

unsafe fn encode_handle(slot: usize, stamp: u32) -> isize {
    (((stamp as usize) << HANDLE_TAG_SHIFT) | slot) as isize
}

/// Legacy numeric slot values are accepted only for the first installation in
/// a slot (stamp 1). Every reuse requires the generation-tagged value returned
/// by creation/receive/resolve. Thus a snapshot taken before deletion can
/// never name a newly installed capability in the same slot.
unsafe fn decode_handle(cur: usize, handle: usize) -> Option<usize> {
    let slot = handle & HANDLE_SLOT_MASK;
    if slot >= MAX_CAPS || handle & HANDLE_RESERVED_MASK != 0 {
        return None;
    }
    let tag = handle >> HANDLE_TAG_SHIFT;
    let stamp = CAP_STAMPS[cur][slot];
    if stamp == 0 {
        return None;
    }
    if tag == 0 {
        if stamp != 1 { return None; }
    } else if tag > u32::MAX as usize || tag as u32 != stamp {
        return None;
    }
    Some(slot)
}

unsafe fn lookup_cap_raw(cur: usize, handle: usize) -> Option<Cap> {
    let slot = decode_handle(cur, handle)?;
    let cap = (*task_ptr(cur)).caps[slot];
    if cap.valid { Some(cap) } else { None }
}

unsafe fn lookup_rights(cur: usize, handle: usize, kind: u8, required: u32) -> Result<Cap, isize> {
    let Some(cap) = lookup_cap_raw(cur, handle) else {
        return Err(ERR_BADF);
    };
    if cap.kind != kind || !object_alive(&cap) {
        return Err(ERR_BADF);
    }
    if cap.rights & required != required {
        return Err(ERR_PERM);
    }
    Ok(cap)
}

fn allowed_rights(kind: u8) -> Option<u32> {
    Some(match kind {
        KIND_AUTHORITY => RIGHT_AUTH_ALL as u32,
        KIND_ENDPOINT => (RIGHT_SEND | RIGHT_RECV) as u32,
        KIND_NOTIFICATION => (RIGHT_NOTIFY | RIGHT_WAIT) as u32,
        KIND_AS => (RIGHT_MAP | RIGHT_UNMAP | RIGHT_PROTECT) as u32,
        KIND_TASK => (RIGHT_TCTL | RIGHT_GRANT) as u32,
        KIND_FRAME => (PROT_READ | PROT_WRITE | PROT_EXEC | RIGHT_DONATE) as u32,
        KIND_MMIO => (PROT_READ | PROT_WRITE) as u32,
        // Reply capabilities are non-derivable and non-grantable.
        KIND_REPLY => 0,
        _ => return None,
    })
}

unsafe fn cap_alloc_locked(
    task: usize,
    kind: u8,
    idx: usize,
    gen: u16,
    rights: u32,
    parent: (u16, u16, u32),
    add_ref: bool,
) -> isize {
    let slot = {
        let t = &*task_ptr(task);
        let mut found = None;
        for s in 0..MAX_CAPS {
            if !t.caps[s].valid {
                found = Some(s);
                break;
            }
        }
        match found {
            Some(s) => s,
            None => return ERR_NOMEM,
        }
    };
    let stamp = bump_stamp(task, slot);
    if add_ref {
        obj_ref_inc(kind, idx);
    }
    let t = &mut *task_ptr(task);
    t.caps[slot] = Cap {
        kind,
        valid: true,
        idx: idx as u16,
        gen,
        rights,
        parent_task: parent.0,
        parent_slot: parent.1,
        parent_stamp: parent.2,
    };
    encode_handle(slot, stamp)
}

/// Install a capability at an explicit receiver-chosen slot. Used by
/// SYS_CAP_GRANT and in-transit transfer so the API's slot contract is exact
/// even when lower-numbered slots are free.
unsafe fn cap_alloc_at_locked(
    task: usize,
    slot: usize,
    kind: u8,
    idx: usize,
    gen: u16,
    rights: u32,
    parent: (u16, u16, u32),
    add_ref: bool,
) -> isize {
    if slot >= MAX_CAPS {
        return ERR_INVAL;
    }
    if (*task_ptr(task)).caps[slot].valid {
        return ERR_BUSY;
    }
    if add_ref {
        obj_ref_inc(kind, idx);
    }
    // Allocate the stamp before exposing the slot as valid.
    let _ = bump_stamp(task, slot);
    let t = &mut *task_ptr(task);
    t.caps[slot] = Cap {
        kind,
        valid: true,
        idx: idx as u16,
        gen,
        rights,
        parent_task: parent.0,
        parent_slot: parent.1,
        parent_stamp: parent.2,
    };
    slot as isize
}

unsafe fn cap_remove_locked(task: usize, slot: usize) -> bool {
    if task >= MAX_TASKS || slot >= MAX_CAPS {
        return false;
    }
    let cap = {
        let t = &mut *task_ptr(task);
        if !t.caps[slot].valid {
            return false;
        }
        let c = t.caps[slot];
        t.caps[slot] = EMPTY_CAP;
        bump_stamp(task, slot);
        c
    };
    obj_ref_dec(cap.kind, cap.idx as usize);
    if cap.kind == KIND_TASK {
        let target = cap.idx as usize;
        if target < MAX_TASKS {
            let t = &*task_ptr(target);
            // An unstarted task with no remaining TCB caps can never be
            // started or joined; reclaim it instead of leaving a zombie.
            if t.state == TaskState::Created && t.refs == 1 {
                finish_task_locked(target, status_killed(), FinishKind::Killed);
            }
        }
    }
    true
}

// ---------------------------------------------------------------------------
// Endpoint message buffers and wait-queue promotion.
// ---------------------------------------------------------------------------

/// Drop kernel-owned resources held by a message that will never be
/// received (endpoint destruction or cancelled blocked sender).
/// Move a validated capability out of a task without dropping its object
/// reference. Used only after every SYS_CAP_SEND resource check has passed.
unsafe fn cap_take_locked(task: usize, slot: usize) -> Cap {
    let t = &mut *task_ptr(task);
    let c = t.caps[slot];
    t.caps[slot] = EMPTY_CAP;
    bump_stamp(task, slot);
    c
}

unsafe fn release_message_locked(msg: &Message) {
    for i in 0..(msg.caps_count as usize).min(MAX_MSG_CAPS) {
        let c = msg.caps[i];
        obj_ref_dec(c.kind, c.idx as usize);
    }
    if msg.reply != NO_OBJ {
        obj_ref_dec(KIND_REPLY, msg.reply as usize);
    }
}

unsafe fn ep_push_back(ep: usize, msg: Message) {
    let e = &mut *endpoint_ptr(ep);
    if (e.count as usize) >= MSG_DEPTH {
        panic!("endpoint buffer overflow");
    }
    e.msgs[e.count as usize] = msg;
    e.count += 1;
}

unsafe fn ep_pop_front(ep: usize) -> Message {
    let e = &mut *endpoint_ptr(ep);
    if e.count == 0 {
        panic!("endpoint underflow");
    }
    let msg = e.msgs[0];
    for i in 1..(e.count as usize) {
        e.msgs[i - 1] = e.msgs[i];
    }
    e.count -= 1;
    msg
}

unsafe fn promote_sender_locked(ep: usize) {
    let sender = wq_pop(addr_of_mut!((*endpoint_ptr(ep)).send_q));
    let Some(s) = sender else { return };
    let msg = (*task_ptr(s)).wait_msg;
    ep_push_back(ep, msg);
    {
        let t = &mut *task_ptr(s);
        t.state = TaskState::Ready;
        t.frame.regs[10] = 0;
    }
    obj_ref_dec(KIND_ENDPOINT, ep);
}

unsafe fn alloc_endpoint_object() -> Result<isize, isize> {
    // Caller is the task receiving the capability.
    let mut free = None;
    for i in 0..MAX_ENDPOINTS {
        if !(*endpoint_ptr(i)).used {
            free = Some(i);
            break;
        }
    }
    let Some(ep) = free else { return Err(ERR_NOMEM) };
    let e = &mut *endpoint_ptr(ep);
    e.used = true;
    e.gen = next_gen16(e.gen);
    e.refs = 1;
    e.count = 0;
    e.msgs = [EMPTY_MSG; MSG_DEPTH];
    e.send_q = EMPTY_WAIT_QUEUE;
    e.recv_q = EMPTY_WAIT_QUEUE;
    Ok(ep as isize)
}

// ---------------------------------------------------------------------------
// Notification and PLIC interrupt delegation.
// ---------------------------------------------------------------------------

const PLIC_BASE: usize = 0x0c00_0000;
const PLIC_PRIORITY: usize = PLIC_BASE;
const PLIC_ENABLE_BASE: usize = PLIC_BASE + 0x2000;
const PLIC_CONTEXT_BASE: usize = PLIC_BASE + 0x20_0000;
const PLIC_MAX_SOURCES: usize = 1023;

fn plic_read(addr: usize) -> u32 {
    unsafe { read_volatile(addr as *const u32) }
}
fn plic_write(addr: usize, value: u32) {
    unsafe { write_volatile(addr as *mut u32, value) };
}

/// Enable or disable one PLIC source on the S-mode context of every online
/// hart. Using all harts keeps delegated interrupts delivery-safe when a
/// driver task is migrated by the scheduler.
pub unsafe fn plic_set_enable_all(irq: usize, enable: bool) {
    if irq == 0 || irq > PLIC_MAX_SOURCES {
        return;
    }
    let mask = crate::ONLINE_MASK.load(core::sync::atomic::Ordering::Acquire);
    for h in 0..crate::MAX_HARTS {
        if mask & (1usize << h) == 0 {
            continue;
        }
        let ctx = 2 * h + 1;
        let addr = PLIC_ENABLE_BASE + ctx * 0x80 + (irq / 32) * 4;
        let mut bits = plic_read(addr);
        let bit = 1u32 << (irq % 32);
        if enable {
            bits |= bit;
        } else {
            bits &= !bit;
        }
        plic_write(addr, bits);
        if enable {
            // OpenSBI leaves the S-mode context threshold non-zero on this
            // platform. With priority 1 and a threshold of 7 every enabled
            // source stays pending forever from the hart's point of view.
            // Arm the S context only when a delegated source is enabled.
            plic_write(PLIC_CONTEXT_BASE + ctx * 0x1000, 0);
        }
    }
}

pub unsafe fn handle_external_irq_locked(hart: usize) {
    let ctx = 2 * hart + 1;
    let claim_addr = PLIC_CONTEXT_BASE + ctx * 0x1000 + 4;
    let irq = plic_read(claim_addr) as usize;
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
    plic_set_enable_all(irq, false);
    // PLIC claim and complete share offset 4: reading claims, writing the
    // claimed id completes. Writing offset 8 leaves the gateway claimed and
    // prevents every later interrupt from the same source.
    plic_write(claim_addr, irq as u32);
    if let Some(i) = found {
        notify_signal_locked(i, 1u64 << (irq & 63));
    } else {
        log(b"aista: unbound external irq=");
        log_dec(irq as u64);
        log(b"\n");
    }
}

/// True when a sleeping task is waiting for a notification constructed from
/// a PLIC source. Such a system is not dead: the idle loop must keep the hart
/// alive and poll its PLIC context for the next delegated device interrupt.
pub unsafe fn external_wake_possible_locked() -> bool {
    for i in 0..MAX_NOTIFICATIONS {
        let n = &*notification_ptr(i);
        if n.used && n.irq != NO_IRQ && n.wait_q.head != NO_OBJ {
            return true;
        }
    }
    false
}

unsafe fn notify_signal_locked(nidx: usize, bits: u64) {
    if bits == 0 {
        return;
    }
    (*notification_ptr(nidx)).word |= bits;
    loop {
        let word = (*notification_ptr(nidx)).word;
        // FIFO among waiters whose requested mask matches currently pending
        // bits. A nonmatching waiter stays queued without losing its place.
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
        wq_remove(
            addr_of_mut!((*notification_ptr(nidx)).wait_q),
            w,
        );
        (*task_ptr(w)).wait_mask = 0;
        let ok = task_root(w)
            .map(|r| copy_to_user(r, ptr, &data).is_ok())
            .unwrap_or(false);
        obj_ref_dec(KIND_NOTIFICATION, nidx);
        if ok {
            let t = &mut *task_ptr(w);
            t.state = TaskState::Ready;
            t.frame.regs[10] = 0;
            // Consume atomically under KERNEL_LOCK only the bits delivered to
            // this waiter. Other matching waiters may consume the remainder
            // in the same signal call; unrelated bits stay pending.
            (*notification_ptr(nidx)).word &= !matched;
        } else {
            let t = &mut *task_ptr(w);
            t.state = TaskState::Running; // transient unowned task for fault cleanup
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
    let Some(n) = free else { return Err(ERR_NOMEM) };
    let obj = &mut *notification_ptr(n);
    obj.used = true;
    obj.gen = next_gen16(obj.gen);
    obj.refs = 1;
    obj.word = 0;
    obj.wait_q = EMPTY_WAIT_QUEUE;
    obj.irq = irq;
    Ok(n)
}

// ---------------------------------------------------------------------------
// Task finalization: remove waits, wake joiners, drop caps, release memory.
// ---------------------------------------------------------------------------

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
            let t = &mut *task_ptr(w);
            t.state = TaskState::Ready;
            t.frame.regs[10] = 0;
        } else {
            let t = &mut *task_ptr(w);
            t.state = TaskState::Running; // transient unowned task for fault cleanup
            finish_task_locked(w, status_fault(ERR_FAULT as usize), FinishKind::Faulted);
        }
    }

    // Revoke every capability owned by the dying task.
    for s in 0..MAX_CAPS {
        if (*task_ptr(idx)).caps[s].valid {
            cap_remove_locked(idx, s);
        }
    }

    // Drop the TCB's private reference on its address space. Waiters cannot
    // run concurrently, and no other hart can be using a Dead/Created TCB.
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

pub unsafe fn alloc_address_space_object(root: usize) -> Option<usize> {
    let mut free = None;
    for i in 0..MAX_AS {
        if !(*as_ptr(i)).used {
            free = Some(i);
            break;
        }
    }
    let idx = free?;
    let a = &mut *as_ptr(idx);
    a.used = true;
    a.gen = next_gen16(a.gen);
    a.refs = 1;
    a.root = root;
    a.attached = 0;
    Some(idx)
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
        // Slot 0 is always free in the freshly initialized TCB.
        return None;
    }
    Some(0)
}

// ---------------------------------------------------------------------------
// Syscall implementations (all with KERNEL_LOCK held by the caller).
// ---------------------------------------------------------------------------

unsafe fn sys_log(cur: usize, ptr: usize, len: usize) -> isize {
    if len > 512 {
        return ERR_INVAL;
    }
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    let mut buf = [0u8; 512];
    if copy_from_user(root, ptr, &mut buf[..len]).is_err() {
        return ERR_FAULT;
    }
    log(&buf[..len]);
    0
}

unsafe fn sys_exit(cur: usize, code: usize) -> isize {
    log(b"aista: exit task=");
    log_dec(cur as u64);
    log(b" code=");
    log_dec(code as u64);
    log(b"\n");
    // Never free the address space still installed in this hart's satp.
    switch_address_space(kernel_root());
    finish_task_locked(cur, status_exit(code), FinishKind::Exited);
    0
}

unsafe fn sys_yield(cur: usize) -> isize {
    let t = &mut *task_ptr(cur);
    if t.state == TaskState::Running {
        t.state = TaskState::Ready;
    }
    0
}

unsafe fn sys_endpoint(cur: usize, auth_handle: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_IPC as u32) {
        return e;
    }
    let ep = match alloc_endpoint_object() {
        Ok(v) => v as usize,
        Err(e) => return e,
    };
    let slot = cap_alloc_locked(
        cur,
        KIND_ENDPOINT,
        ep,
        (*endpoint_ptr(ep)).gen,
        (RIGHT_SEND | RIGHT_RECV) as u32,
        NO_PARENT,
        false,
    );
    if slot < 0 {
        obj_ref_dec(KIND_ENDPOINT, ep);
    }
    slot
}

unsafe fn sys_derive(cur: usize, old_handle: usize, requested: usize) -> isize {
    let Some(old) = lookup_cap_raw(cur, old_handle) else {
        return ERR_BADF;
    };
    if !object_alive(&old) {
        return ERR_BADF;
    }
    // Rights are a 32-bit mask. Never silently discard high bits of the
    // syscall argument: a malformed request must not become a valid subset.
    if requested > u32::MAX as usize {
        return ERR_INVAL;
    }
    let req = requested as u32;
    if req == 0 || req & !allowed_rights(old.kind).unwrap_or(0) != 0 {
        return ERR_INVAL;
    }
    if req & !old.rights != 0 {
        return ERR_PERM;
    }
    let Some(old_slot) = decode_handle(cur, old_handle) else { return ERR_BADF; };
    let parent_stamp = CAP_STAMPS[cur][old_slot];
    cap_alloc_locked(
        cur,
        old.kind,
        old.idx as usize,
        old.gen,
        req,
        (cur as u16, old_slot as u16, parent_stamp),
        true,
    )
}

unsafe fn sys_cap_delete(cur: usize, handle: usize) -> isize {
    let Some(slot) = decode_handle(cur, handle) else { return ERR_BADF; };
    if cap_remove_locked(cur, slot) { 0 } else { ERR_BADF }
}

unsafe fn sys_cap_resolve(cur: usize, raw_slot: usize) -> isize {
    if raw_slot >= MAX_CAPS { return ERR_BADF; }
    let slot = raw_slot;
    let cap = (*task_ptr(cur)).caps[slot];
    if !cap.valid || !object_alive(&cap) { return ERR_BADF; }
    let stamp = CAP_STAMPS[cur][slot];
    if stamp == 0 { return ERR_BADF; }
    encode_handle(slot, stamp)
}

const MARK_WORDS: usize = (MAX_TASKS * MAX_CAPS + 63) / 64;

fn mark_bit(mark: &mut [u64; MARK_WORDS], t: usize, s: usize) {
    mark[(t * MAX_CAPS + s) / 64] |= 1u64 << ((t * MAX_CAPS + s) % 64);
}
fn is_marked(mark: &[u64; MARK_WORDS], t: usize, s: usize) -> bool {
    mark[(t * MAX_CAPS + s) / 64] & (1u64 << ((t * MAX_CAPS + s) % 64)) != 0
}

unsafe fn sys_revoke(cur: usize, handle: usize) -> isize {
    let Some(root_cap) = lookup_cap_raw(cur, handle) else {
        return ERR_BADF;
    };
    if !object_alive(&root_cap) {
        return ERR_BADF;
    }
    let Some(root_slot) = decode_handle(cur, handle) else { return ERR_BADF; };
    let mut marked = [0u64; MARK_WORDS];
    mark_bit(&mut marked, cur, root_slot);
    loop {
        let mut changed = false;
        for t in 0..MAX_TASKS {
            for s in 0..MAX_CAPS {
                if is_marked(&marked, t, s) {
                    continue;
                }
                let cap = (*task_ptr(t)).caps[s];
                if !cap.valid || cap.parent_task == NO_OBJ {
                    continue;
                }
                let pt = cap.parent_task as usize;
                let ps = cap.parent_slot as usize;
                if pt < MAX_TASKS
                    && ps < MAX_CAPS
                    && is_marked(&marked, pt, ps)
                    && CAP_STAMPS[pt][ps] == cap.parent_stamp
                {
                    mark_bit(&mut marked, t, s);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    for t in 0..MAX_TASKS {
        for s in 0..MAX_CAPS {
            if is_marked(&marked, t, s) && !(t == cur && s == root_slot) {
                cap_remove_locked(t, s);
            }
        }
    }
    0
}

unsafe fn sys_cap_grant(
    cur: usize,
    tcb_handle: usize,
    dest_slot: usize,
    src_handle: usize,
    requested: usize,
) -> isize {
    let tcap = match lookup_rights(
        cur,
        tcb_handle,
        KIND_TASK,
        (RIGHT_TCTL | RIGHT_GRANT) as u32,
    ) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(src) = lookup_cap_raw(cur, src_handle) else {
        return ERR_BADF;
    };
    if !object_alive(&src) {
        return ERR_BADF;
    }
    if dest_slot >= MAX_CAPS {
        return ERR_INVAL;
    }
    // As in derive, reject reserved high bits instead of truncating a
    // requested privilege mask to the low 32 bits.
    if requested > u32::MAX as usize {
        return ERR_INVAL;
    }
    let req = requested as u32;
    if req == 0 || req & !allowed_rights(src.kind).unwrap_or(0) != 0 {
        return ERR_INVAL;
    }
    if req & !src.rights != 0 {
        return ERR_PERM;
    }
    let target = tcap.idx as usize;
    {
        let t = &*task_ptr(target);
        if t.state == TaskState::Unused || t.state == TaskState::Dead {
            return ERR_INVAL;
        }
        if t.caps[dest_slot].valid {
            return ERR_BUSY;
        }
    }
    let Some(src_slot) = decode_handle(cur, src_handle) else { return ERR_BADF; };
    let parent_stamp = CAP_STAMPS[cur][src_slot];
    cap_alloc_at_locked(
        target,
        dest_slot,
        src.kind,
        src.idx as usize,
        src.gen,
        req,
        (cur as u16, src_slot as u16, parent_stamp),
        true,
    )
}

unsafe fn sys_as_create(cur: usize, auth_handle: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_AS as u32) {
        return e;
    }
    let Some(root) = create_user_root() else { return ERR_NOMEM };
    let Some(as_idx) = alloc_address_space_object(root) else {
        // create_user_root owns both the root and its PLIC leaf table; release
        // both instead of leaking the leaf table when AS slots are exhausted.
        destroy_address_space(root);
        return ERR_NOMEM;
    };
    let slot = cap_alloc_locked(
        cur,
        KIND_AS,
        as_idx,
        (*as_ptr(as_idx)).gen,
        (RIGHT_MAP | RIGHT_UNMAP | RIGHT_PROTECT) as u32,
        NO_PARENT,
        false,
    );
    if slot < 0 {
        obj_ref_dec(KIND_AS, as_idx);
    }
    slot
}

unsafe fn sys_frame_alloc(cur: usize, auth_handle: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_FRAME as u32) {
        return e;
    }
    let Some(ppn) = alloc_frame_page() else { return ERR_NOMEM };
    let slot = cap_alloc_locked(
        cur,
        KIND_FRAME,
        ppn,
        PAGE_GEN[ppn],
        (PROT_READ | PROT_WRITE | PROT_EXEC | RIGHT_DONATE) as u32,
        NO_PARENT,
        false,
    );
    if slot < 0 {
        obj_ref_dec(KIND_FRAME, ppn);
    }
    slot
}

unsafe fn sys_frame_donate(cur: usize, frame_handle: usize) -> isize {
    let cap = match lookup_rights(cur, frame_handle, KIND_FRAME, RIGHT_DONATE as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(frame_slot) = decode_handle(cur, frame_handle) else { return ERR_BADF; };
    let ppn = cap.idx as usize;
    if !crate::memory::bank_frame(ppn) {
        return ERR_BUSY;
    }
    // The reference formerly owned by this capability is now the bank's
    // reference. Do not decrement it: clear the handle and advance its stamp.
    let c = {
        let t = &mut *task_ptr(cur);
        let c = t.caps[frame_slot];
        t.caps[frame_slot] = EMPTY_CAP;
        bump_stamp(cur, frame_slot);
        c
    };
    let _ = c;
    0
}

unsafe fn sys_frame_write(
    cur: usize,
    frame_handle: usize,
    ptr: usize,
    len: usize,
    offset: usize,
) -> isize {
    let cap = match lookup_rights(cur, frame_handle, KIND_FRAME, RIGHT_WRITE as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    if len > PAGE_SIZE || offset > PAGE_SIZE - len {
        return ERR_INVAL;
    }
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    if !user_range_ok(root, ptr, len, false) {
        return ERR_FAULT;
    }
    let dst = page_addr(cap.idx as usize) + offset;
    for i in 0..len {
        let pa = translate_user(root, ptr + i, false).ok_or(ERR_FAULT).unwrap_or(0);
        if pa == 0 {
            return ERR_FAULT;
        }
        let b = read_volatile(pa as *const u8);
        write_volatile((dst + i) as *mut u8, b);
    }
    fence_rw();
    0
}

unsafe fn sys_map(
    cur: usize,
    hart: usize,
    as_handle: usize,
    frame_handle: usize,
    va: usize,
    prot: usize,
) -> isize {
    let as_cap = match lookup_rights(cur, as_handle, KIND_AS, RIGHT_MAP as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let frame_cap = match lookup_rights(cur, frame_handle, KIND_FRAME, 0) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(flags) = user_pte_flags(prot) else { return ERR_INVAL };
    if (prot as u32) & !frame_cap.rights != 0 {
        return ERR_PERM;
    }
    let as_idx = as_cap.idx as usize;
    let root = (*as_ptr(as_idx)).root;
    let ppn = frame_cap.idx as usize;
    match map_user(root, va, page_addr(ppn), flags) {
        Ok(()) => {
            frame_ref_inc(ppn);
            crate::tlb_shootdown_locked(hart);
            0
        }
        Err(e) => e,
    }
}

unsafe fn sys_unmap(cur: usize, hart: usize, as_handle: usize, va: usize) -> isize {
    let as_cap = match lookup_rights(cur, as_handle, KIND_AS, RIGHT_UNMAP as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let as_idx = as_cap.idx as usize;
    let root = (*as_ptr(as_idx)).root;
    let Some((pa, _old)) = unmap_user(root, va) else {
        return ERR_NOENT;
    };
    // Retire remote translations before dropping the PTE's reference. If
    // this was the last reference, frame_ref_dec returns the frame to the
    // allocator immediately; reclaiming it before shootdown completes would
    // let another task zero or reuse it while a stale user TLB entry remains.
    crate::tlb_shootdown_locked(hart);
    let ppn = page_index(pa);
    if ppn < ARENA_PAGES && PAGE_USED[ppn] && PAGE_IS_FRAME[ppn] {
        frame_ref_dec(ppn);
    }
    0
}

unsafe fn sys_protect(
    cur: usize,
    hart: usize,
    as_handle: usize,
    va: usize,
    prot: usize,
) -> isize {
    let as_cap = match lookup_rights(cur, as_handle, KIND_AS, RIGHT_PROTECT as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(flags) = user_pte_flags(prot) else { return ERR_INVAL };
    let as_idx = as_cap.idx as usize;
    let root = (*as_ptr(as_idx)).root;
    let Some((_pa, leaf)) = user_leaf(root, va) else {
        return ERR_NOENT;
    };
    let current = prot_from_leaf(leaf);
    if prot & !current != 0 {
        return ERR_PERM;
    }
    if !protect_user(root, va, flags) {
        return ERR_NOENT;
    }
    crate::tlb_shootdown_locked(hart);
    0
}

unsafe fn sys_task_create(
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
    let Some(slot) = free_slot else { return ERR_NOMEM };
    // Ensure the caller has a free cap slot before attaching the AS.
    {
        let t = &*task_ptr(cur);
        if !(0..MAX_CAPS).any(|s| !t.caps[s].valid) {
            return ERR_NOMEM;
        }
    }
    let t = &mut *task_ptr(slot);
    let gen = next_gen16(t.gen);
    *t = EMPTY_TASK;
    // A fresh TCB is a fresh capability-table owner even when the task pool
    // index is reused; old task stamps must not make its legacy first-install
    // handles look stale.
    for s in 0..MAX_CAPS { CAP_STAMPS[slot][s] = 0; }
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

unsafe fn sys_task_start(cur: usize, handle: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_TASK, RIGHT_TCTL as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let t = &mut *task_ptr(cap.idx as usize);
    match t.state {
        TaskState::Created => {
            t.state = TaskState::Ready;
            0
        }
        TaskState::Unused => ERR_BADF,
        _ => ERR_BUSY,
    }
}

unsafe fn sys_task_wait(cur: usize, handle: usize, ptr: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_TASK, RIGHT_TCTL as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let target = cap.idx as usize;
    if target == cur {
        return ERR_INVAL;
    }
    // WAIT is a non-blocking graph edge check: reject before changing state
    // if target already waits (directly or transitively) for the caller.
    // Otherwise two tasks could both become permanently BlockedWait with no
    // running task able to exit or be waited on.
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
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    if !user_range_ok(root, ptr, 8, true) {
        return ERR_FAULT;
    }
    let (state, status) = {
        let t = &*task_ptr(target);
        (t.state, t.exit_status)
    };
    if state == TaskState::Dead {
        let data = status.to_ne_bytes();
        return if copy_to_user(root, ptr, &data).is_ok() { 0 } else { ERR_FAULT };
    }
    let t = &mut *task_ptr(cur);
    t.state = TaskState::BlockedWait { tcb: target as u16, ptr };
    0
}

unsafe fn sys_task_kill(cur: usize, handle: usize) -> isize {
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
            for h in 0..crate::MAX_HARTS {
                if crate::HART_CURRENT[h] == target {
                    crate::send_ipi(h);
                    break;
                }
            }
            0
        }
        _ => {
            log(b"aista: kill task=");
            log_dec(target as u64);
            log(b"\n");
            finish_task_locked(target, status_killed(), FinishKind::Killed);
            0
        }
    }
}

unsafe fn sys_notify_create(cur: usize, auth_handle: usize) -> isize {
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

unsafe fn sys_notify_signal(cur: usize, handle: usize, bits: usize) -> isize {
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

unsafe fn sys_notify_wait(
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
    let Some(root) = task_root(cur) else { return ERR_FAULT };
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
        t.state = TaskState::BlockedNotify { notif: n as u16, ptr };
        t.wait_mask = mask;
    }
    wq_push(addr_of_mut!((*notification_ptr(n)).wait_q), cur);
    obj_ref_inc(KIND_NOTIFICATION, n);
    0
}

unsafe fn sys_irq_create(cur: usize, auth_handle: usize, irq: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_IRQ as u32) {
        return e;
    }
    if irq == 0 || irq > PLIC_MAX_SOURCES {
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
    plic_write(PLIC_PRIORITY + irq * 4, 1);
    plic_set_enable_all(irq, true);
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

unsafe fn sys_notify_ack(cur: usize, handle: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_NOTIFICATION, RIGHT_WAIT as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let n = &*notification_ptr(cap.idx as usize);
    if n.irq == NO_IRQ {
        return ERR_INVAL;
    }
    plic_set_enable_all(n.irq as usize, true);
    0
}

unsafe fn sys_send(cur: usize, handle: usize, ptr: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_SEND as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, ptr, &mut msg.bytes).is_err() {
        return ERR_FAULT;
    }
    let ep = cap.idx as usize;

    // Direct rendezvous with a blocked receiver avoids buffering.
    loop {
        let rx = wq_pop(addr_of_mut!((*endpoint_ptr(ep)).recv_q));
        let Some(r) = rx else { break };
        let recv_ptr = match (*task_ptr(r)).state {
            TaskState::BlockedRecv { ptr, .. } => ptr,
            _ => panic!("recv queue holds wrong state"),
        };
        {
            let t = &mut *task_ptr(r);
            t.state = TaskState::Running; // transient unowned task while copying
            // A plain message completes the wait, so any reserved Reply slot
            // from SYS_RECV_REPLY must not survive into a later plain receive.
            t.recv_reply_slot = NO_OBJ;
        }
        let ok = task_root(r)
            .map(|rr| copy_to_user(rr, recv_ptr, &msg.bytes).is_ok())
            .unwrap_or(false);
        obj_ref_dec(KIND_ENDPOINT, ep);
        if ok {
            let t = &mut *task_ptr(r);
            t.state = TaskState::Ready;
            t.frame.regs[10] = 0;
            return 0;
        }
        finish_task_locked(r, status_fault(ERR_FAULT as usize), FinishKind::Faulted);
    }

    if ((*endpoint_ptr(ep)).count as usize) < MSG_DEPTH {
        ep_push_back(ep, msg);
        return 0;
    }
    {
        let t = &mut *task_ptr(cur);
        t.wait_msg = msg;
        t.state = TaskState::BlockedSend { ep: ep as u16 };
    }
    wq_push(addr_of_mut!((*endpoint_ptr(ep)).send_q), cur);
    obj_ref_inc(KIND_ENDPOINT, ep);
    0
}

/// Only live, derivable leaf capabilities may move in a message. AUTHORITY is
/// kernel-root authority and REPLY is bound to one caller, so neither is
/// transferable. Requiring a leaf keeps the derivation/revocation parent
/// links valid across the move without retargeting another task's tree.
unsafe fn cap_transferable_locked(cur: usize, slot: usize) -> bool {
    let cap = (*task_ptr(cur)).caps[slot];
    if !cap.valid || !object_alive(&cap) {
        return false;
    }
    if matches!(cap.kind, KIND_AUTHORITY | KIND_REPLY) {
        return false;
    }
    let stamp = CAP_STAMPS[cur][slot];
    for t in 0..MAX_TASKS {
        let task = &*task_ptr(t);
        if task.state == TaskState::Unused {
            continue;
        }
        for s in 0..MAX_CAPS {
            let child = task.caps[s];
            if child.valid
                && child.parent_task as usize == cur
                && child.parent_slot as usize == slot
                && child.parent_stamp == stamp
            {
                return false;
            }
        }
    }
    true
}

/// Nonblocking SEND carrying up to MAX_MSG_CAPS capabilities. All source and
/// queue checks happen before any capability is moved. On success each moved
/// capability's reference is owned by the queued message; on every error the
/// sender, endpoint and object reference counts remain untouched.
unsafe fn finish_send_caps(cur: usize, ep: usize, mut msg: Message, slots: &[u16]) -> isize {
    for i in 0..slots.len() {
        let slot = slots[i] as usize;
        if slot >= MAX_CAPS || !cap_transferable_locked(cur, slot) {
            return ERR_BADF;
        }
        for j in 0..i {
            if slots[j] == slots[i] { return ERR_INVAL; }
        }
    }
    if ((*endpoint_ptr(ep)).count as usize) >= MSG_DEPTH {
        return ERR_AGAIN;
    }
    // No fallible operation remains. Move capabilities into the message and
    // enqueue it as one atomic kernel critical section.
    msg.caps_count = slots.len() as u8;
    for i in 0..slots.len() {
        let moved = cap_take_locked(cur, slots[i] as usize);
        msg.caps[i] = TransferredCap { kind: moved.kind, idx: moved.idx, gen: moved.gen, rights: moved.rights };
    }
    ep_push_back(ep, msg);
    0
}

unsafe fn sys_send_caps(cur: usize, handle: usize, msg_ptr: usize, handles_ptr: usize, count: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_SEND as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    if count > MAX_MSG_CAPS { return ERR_INVAL; }
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, msg_ptr, &mut msg.bytes).is_err() { return ERR_FAULT; }
    let mut slots = [0u16; MAX_MSG_CAPS];
    if count != 0 {
        let mut raw = [0u8; 2 * MAX_MSG_CAPS];
        if copy_from_user(root, handles_ptr, &mut raw[..count * 2]).is_err() { return ERR_FAULT; }
        for i in 0..count {
            let slot = u16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]);
            // The legacy u16 form has no tag to authenticate a reused slot;
            // retain it only for the first installation of each task slot.
            if slot as usize >= MAX_CAPS || CAP_STAMPS[cur][slot as usize] != 1 { return ERR_BADF; }
            slots[i] = slot;
        }
    }
    finish_send_caps(cur, cap.idx as usize, msg, &slots[..count])
}

unsafe fn sys_send_caps_tagged(cur: usize, handle: usize, msg_ptr: usize, handles_ptr: usize, count: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_SEND as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    if count > MAX_MSG_CAPS { return ERR_INVAL; }
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, msg_ptr, &mut msg.bytes).is_err() { return ERR_FAULT; }
    let mut slots = [0u16; MAX_MSG_CAPS];
    if count != 0 {
        let mut raw = [0u8; 8 * MAX_MSG_CAPS];
        if copy_from_user(root, handles_ptr, &mut raw[..count * 8]).is_err() { return ERR_FAULT; }
        for i in 0..count {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&raw[i * 8..i * 8 + 8]);
            let encoded = u64::from_le_bytes(bytes) as usize;
            let Some(slot) = decode_handle(cur, encoded) else { return ERR_BADF };
            slots[i] = slot as u16;
        }
    }
    finish_send_caps(cur, cap.idx as usize, msg, &slots[..count])
}

/// Nonblocking RECV_CAPS. `slot_count` must exactly match the number of
/// capabilities attached to the FIFO head. Every destination slot is checked
/// (range, uniqueness, currently empty) before the message is dequeued or any
/// slot changes. Installed capabilities retain exactly the sender's rights.
unsafe fn sys_recv_caps(
    cur: usize,
    handle: usize,
    msg_ptr: usize,
    slots_ptr: usize,
    slot_count: usize,
) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_RECV as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    if slot_count > MAX_MSG_CAPS {
        return ERR_INVAL;
    }
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    if !user_range_ok(root, msg_ptr, MESSAGE_SIZE, true) {
        return ERR_FAULT;
    }
    let mut slots = [0u16; MAX_MSG_CAPS];
    if slot_count != 0 {
        let mut raw = [0u8; 2 * MAX_MSG_CAPS];
        if copy_from_user(root, slots_ptr, &mut raw[..slot_count * 2]).is_err() {
            return ERR_FAULT;
        }
        for i in 0..slot_count {
            slots[i] = u16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]);
        }
    }
    let ep = cap.idx as usize;
    if (*endpoint_ptr(ep)).count == 0 {
        return ERR_AGAIN;
    }
    let msg = (*endpoint_ptr(ep)).msgs[0];
    if msg.caps_count as usize != slot_count {
        return ERR_INVAL;
    }
    for i in 0..slot_count {
        let s = slots[i] as usize;
        if s >= MAX_CAPS {
            return ERR_INVAL;
        }
        if (*task_ptr(cur)).caps[s].valid {
            return ERR_BUSY;
        }
        for j in 0..i {
            if slots[j] == slots[i] {
                return ERR_INVAL;
            }
        }
    }
    // Copy can still fault. Do it before dequeue/installation so a bad
    // userspace destination has no kernel-visible side effect.
    if copy_to_user(root, msg_ptr, &msg.bytes).is_err() {
        return ERR_FAULT;
    }
    let mut installed = 0isize;
    for i in 0..slot_count {
        let c = msg.caps[i];
        let slot = cap_alloc_at_locked(
            cur,
            slots[i] as usize,
            c.kind,
            c.idx as usize,
            c.gen,
            c.rights,
            NO_PARENT,
            false, // take over the reference already owned by the message
        );
        if slot < 0 {
            // Unreachable after the checks above; retained as a hard guard.
            panic!("RECV_CAPS installation failed after validation");
        }
        installed += 1;
    }
    ep_pop_front(ep);
    promote_sender_locked(ep);
    installed
}

unsafe fn sys_recv(cur: usize, handle: usize, ptr: usize, nonblocking: bool) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_RECV as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    if !user_range_ok(root, ptr, MESSAGE_SIZE, true) {
        return ERR_FAULT;
    }
    let ep = cap.idx as usize;
    let count = (*endpoint_ptr(ep)).count;
    if count > 0 {
        let msg = (*endpoint_ptr(ep)).msgs[0];
        if msg.reply != NO_OBJ || msg.caps_count != 0 {
            // A call or an in-transit capability needs its dedicated receive
            // contract. Plain receive must not consume or drop either.
            return ERR_INVAL;
        }
        if copy_to_user(root, ptr, &msg.bytes).is_err() {
            return ERR_FAULT;
        }
        ep_pop_front(ep);
        promote_sender_locked(ep);
        return 0;
    }
    if nonblocking {
        return ERR_AGAIN;
    }
    {
        let t = &mut *task_ptr(cur);
        t.state = TaskState::BlockedRecv { ep: ep as u16, ptr };
    }
    wq_push(addr_of_mut!((*endpoint_ptr(ep)).recv_q), cur);
    obj_ref_inc(KIND_ENDPOINT, ep);
    0
}

unsafe fn alloc_reply(cur: usize, ptr: usize) -> Option<usize> {
    for i in 0..MAX_REPLIES {
        let r = &mut *reply_ptr(i);
        if !r.used {
            r.used = true;
            r.gen = next_gen16(r.gen);
            r.refs = 1; // owned by the pending call message
            r.replied = false;
            r.cancelled = false;
            r.caller = cur as u16;
            r.caller_ptr = ptr;
            return Some(i);
        }
    }
    None
}

/// Synchronous request. The caller blocks until the receiver uses the
/// unforgeable Reply capability installed by SYS_RECV_REPLY. Calls are queued
/// in the endpoint's bounded buffer; if it is full the caller gets ERR_AGAIN
/// without allocating a Reply or modifying the endpoint.
unsafe fn sys_call(cur: usize, handle: usize, send_ptr: usize, recv_ptr: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_SEND as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    if !user_range_ok(root, recv_ptr, MESSAGE_SIZE, true) {
        return ERR_FAULT;
    }
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, send_ptr, &mut msg.bytes).is_err() {
        return ERR_FAULT;
    }
    let ep = cap.idx as usize;
    if ((*endpoint_ptr(ep)).count as usize) >= MSG_DEPTH {
        return ERR_AGAIN;
    }
    let Some(ridx) = alloc_reply(cur, recv_ptr) else { return ERR_NOMEM };
    msg.reply = ridx as u16;
    let rid = ridx as u16;
    {
        let t = &mut *task_ptr(cur);
        t.state = TaskState::BlockedReply { reply: rid, ptr: recv_ptr };
    }

    // Direct delivery to a receiver that is already blocked in RECV_REPLY.
    // A receiver blocked in plain RECV cannot consume a call and is left
    // untouched; the call is buffered instead (endpoint FIFO is preserved).
    let head = (*endpoint_ptr(ep)).recv_q.head;
    if head != NO_OBJ {
        let rr = head as usize;
        let reserved = (*task_ptr(rr)).recv_reply_slot;
        if reserved != NO_OBJ {
            let recv_ptr = match (*task_ptr(rr)).state {
                TaskState::BlockedRecv { ptr, .. } => ptr,
                _ => panic!("recv queue holds wrong state"),
            };
            wq_pop(addr_of_mut!((*endpoint_ptr(ep)).recv_q));
            (*task_ptr(rr)).state = TaskState::Running;
            let ok = task_root(rr)
                .map(|r| copy_to_user(r, recv_ptr, &msg.bytes).is_ok())
                .unwrap_or(false);
            let slot = if ok {
                let r = &*reply_ptr(ridx);
                let at = if (reserved as usize) < MAX_CAPS {
                    cap_alloc_at_locked(
                        rr,
                        reserved as usize,
                        KIND_REPLY,
                        ridx,
                        r.gen,
                        0,
                        NO_PARENT,
                        true,
                    )
                } else {
                    ERR_INVAL
                };
                if at >= 0 {
                    encode_handle(reserved as usize, CAP_STAMPS[rr][reserved as usize])
                } else {
                    // Another task installed into the reserved slot while the
                    // receiver was blocked; fall back to any free slot.
                    cap_alloc_locked(rr, KIND_REPLY, ridx, r.gen, 0, NO_PARENT, true)
                }
            } else {
                ERR_FAULT
            };
            obj_ref_dec(KIND_ENDPOINT, ep);
            if slot >= 0 {
                {
                    let t = &mut *task_ptr(rr);
                    t.recv_reply_slot = NO_OBJ;
                    t.state = TaskState::Ready;
                    t.frame.regs[10] = slot as usize;
                }
                // Transfer the message's Reply reference to the new cap.
                obj_ref_dec(KIND_REPLY, ridx);
                return 0;
            }
            finish_task_locked(rr, status_fault(ERR_FAULT as usize), FinishKind::Faulted);
            // Last message reference disappears: wake the blocked caller with
            // ERR_NOENT and report the same value here so the trap return path
            // cannot overwrite it with a success code.
            obj_ref_dec(KIND_REPLY, ridx);
            return ERR_NOENT;
        }
    }

    ep_push_back(ep, msg);
    0
}

/// Receive a normal message or a call. For a call the kernel installs the
/// Reply capability in the caller-chosen free slot `slot` atomically with
/// removing the message. Returns that slot number, or 0 for a normal message.
unsafe fn sys_recv_reply(cur: usize, handle: usize, ptr: usize, slot: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_RECV as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    if slot >= MAX_CAPS {
        return ERR_INVAL;
    }
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    if !user_range_ok(root, ptr, MESSAGE_SIZE, true) {
        return ERR_FAULT;
    }
    if (*task_ptr(cur)).caps[slot].valid {
        return ERR_BUSY;
    }
    let ep = cap.idx as usize;
    if (*endpoint_ptr(ep)).count > 0 {
        let msg = (*endpoint_ptr(ep)).msgs[0];
        if msg.caps_count != 0 {
            return ERR_INVAL;
        }
        #[cfg(aista_fault_suite)]
        if injected_copy_fault() {
            return ERR_FAULT;
        }
        if copy_to_user(root, ptr, &msg.bytes).is_err() {
            return ERR_FAULT;
        }
        if msg.reply != NO_OBJ {
            let ridx = msg.reply as usize;
            let gen = (*reply_ptr(ridx)).gen;
            let at = cap_alloc_at_locked(
                cur,
                slot,
                KIND_REPLY,
                ridx,
                gen,
                0,
                NO_PARENT,
                true,
            );
            if at < 0 {
                return ERR_NOMEM;
            }
            // Install at the caller-chosen slot and return its tagged handle.
            let installed = encode_handle(slot, CAP_STAMPS[cur][slot]);
            ep_pop_front(ep);
            obj_ref_dec(KIND_REPLY, ridx);
            promote_sender_locked(ep);
            return installed;
        }
        ep_pop_front(ep);
        promote_sender_locked(ep);
        return 0;
    }
    {
        let t = &mut *task_ptr(cur);
        t.state = TaskState::BlockedRecv { ep: ep as u16, ptr };
        t.recv_reply_slot = slot as u16;
    }
    wq_push(addr_of_mut!((*endpoint_ptr(ep)).recv_q), cur);
    obj_ref_inc(KIND_ENDPOINT, ep);
    0
}

/// Consume a one-shot Reply capability. Wrong/replayed/cancelled handles fail
/// and cannot touch a newer Reply that happens to reuse the same slot/object.
unsafe fn sys_reply(cur: usize, handle: usize, ptr: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_REPLY, 0) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(reply_slot) = decode_handle(cur, handle) else { return ERR_BADF; };
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, ptr, &mut msg.bytes).is_err() {
        return ERR_FAULT;
    }
    let ridx = cap.idx as usize;
    let (replied, cancelled, caller, cptr) = {
        let r = &*reply_ptr(ridx);
        (r.replied, r.cancelled, r.caller, r.caller_ptr)
    };
    if replied || cancelled || caller == NO_OBJ || caller as usize >= MAX_TASKS {
        // Consume even a stale/cancelled capability so it cannot be replayed.
        cap_remove_locked(cur, reply_slot);
        return ERR_NOENT;
    }
    let c = caller as usize;
    let still_waiting = match (*task_ptr(c)).state {
        TaskState::BlockedReply { reply, .. } => reply as usize == ridx,
        _ => false,
    };
    if !still_waiting {
        cap_remove_locked(cur, reply_slot);
        return ERR_NOENT;
    }
    {
        let r = &mut *reply_ptr(ridx);
        r.replied = true;
        r.caller = NO_OBJ;
        r.caller_ptr = 0;
    }
    let ok = task_root(c)
        .map(|r| copy_to_user(r, cptr, &msg.bytes).is_ok())
        .unwrap_or(false);
    if ok {
        let t = &mut *task_ptr(c);
        t.state = TaskState::Ready;
        t.frame.regs[10] = 0;
    } else {
        (*task_ptr(c)).state = TaskState::Running;
        finish_task_locked(c, status_fault(ERR_FAULT as usize), FinishKind::Faulted);
    }
    cap_remove_locked(cur, reply_slot);
    0
}

/// Derive a device-MMIO capability from bootstrap authority. The allocatable
/// window is deliberately restricted to low device MMIO, disjoint from RAM
/// and from the PLIC pages retained for kernel use.
unsafe fn sys_mmio_create(cur: usize, auth_handle: usize, base: usize, pages: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_MMIO as u32) {
        return e;
    }
    const MMIO_LOW: usize = 0x1000_0000;
    const MMIO_HIGH: usize = 0x4000_0000;
    if base & (PAGE_SIZE - 1) != 0 || pages == 0 || pages > 8 {
        return ERR_INVAL;
    }
    let Some(end) = base.checked_add(pages * PAGE_SIZE) else {
        return ERR_INVAL;
    };
    if base < MMIO_LOW || end > MMIO_HIGH {
        return ERR_INVAL;
    }
    let mut free = None;
    for i in 0..MAX_MMIO {
        if !(*mmio_ptr(i)).used {
            free = Some(i);
            break;
        }
    }
    let Some(slot) = free else { return ERR_NOMEM };
    let m = &mut *mmio_ptr(slot);
    *m = EMPTY_MMIO;
    m.used = true;
    m.gen = next_gen16(m.gen);
    m.refs = 1;
    m.base = base;
    m.pages = pages;
    let cap = cap_alloc_locked(
        cur,
        KIND_MMIO,
        slot,
        m.gen,
        (PROT_READ | PROT_WRITE) as u32,
        NO_PARENT,
        false,
    );
    if cap < 0 {
        obj_ref_dec(KIND_MMIO, slot);
    }
    cap
}

unsafe fn sys_mmio_map(
    cur: usize,
    hart: usize,
    as_handle: usize,
    mmio_handle: usize,
    va: usize,
    prot: usize,
) -> isize {
    let as_cap = match lookup_rights(cur, as_handle, KIND_AS, RIGHT_MAP as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let io_cap = match lookup_rights(cur, mmio_handle, KIND_MMIO, 0) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(flags) = user_pte_flags(prot) else { return ERR_INVAL };
    if (prot as u32) & !io_cap.rights != 0 {
        return ERR_PERM;
    }
    if va & (PAGE_SIZE - 1) != 0 || va >> 38 != 0 {
        return ERR_INVAL;
    }
    let m = &*mmio_ptr(io_cap.idx as usize);
    let bytes = m.pages * PAGE_SIZE;
    if m.base < 0x1000_0000 || m.base.checked_add(bytes).map_or(true, |end| end > 0x4000_0000) {
        return ERR_INVAL;
    }
    if va.checked_add(bytes).map_or(true, |end| end > (1usize << 38)) {
        return ERR_INVAL;
    }
    let root = (*as_ptr(as_cap.idx as usize)).root;
    let mut mapped = 0usize;
    while mapped < m.pages {
        let offset = mapped * PAGE_SIZE;
        match map_user_io(root, va + offset, m.base + offset, flags) {
            Ok(()) => mapped += 1,
            Err(e) => {
                // Roll back the prefix. No device object is refcounted by a
                // PTE, so the IPI only retires translations before returning.
                for done in 0..mapped {
                    unmap_user(root, va + done * PAGE_SIZE);
                }
                if mapped != 0 {
                    crate::tlb_shootdown_locked(hart);
                }
                return e;
            }
        }
    }
    crate::tlb_shootdown_locked(hart);
    0
}

unsafe fn sys_sched_policy(cur: usize, auth_handle: usize, mode: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_TASK as u32) {
        return e;
    }
    if mode > SCHED_FIXED_PRIORITY { return ERR_INVAL; }
    SCHEDULER_POLICY.store(mode, core::sync::atomic::Ordering::Relaxed);
    0
}

unsafe fn sys_task_priority(cur: usize, handle: usize, priority: usize) -> isize {
    if priority > 7 { return ERR_INVAL; }
    let cap = match lookup_rights(cur, handle, KIND_TASK, RIGHT_TCTL as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let t = &mut *task_ptr(cap.idx as usize);
    if matches!(t.state, TaskState::Unused | TaskState::Dead) { return ERR_BADF; }
    t.priority = priority as u8;
    0
}

/// Restrict a live task to a non-empty subset of online physical harts. The
/// mask is applied the next time the scheduler selects the task; a task that
/// is currently running on an excluded hart keeps that hart until it yields,
/// blocks or is preempted.
unsafe fn sys_task_affinity(cur: usize, handle: usize, mask: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_TASK, RIGHT_TCTL as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let known_harts = (1usize << crate::MAX_HARTS) - 1;
    if mask == 0 || mask & !known_harts != 0 {
        return ERR_INVAL;
    }
    let online = crate::ONLINE_MASK.load(core::sync::atomic::Ordering::Acquire);
    if mask & !online != 0 {
        return ERR_INVAL;
    }
    let t = &mut *task_ptr(cap.idx as usize);
    if matches!(t.state, TaskState::Unused | TaskState::Dead) {
        return ERR_BADF;
    }
    t.affinity = mask as u8;
    0
}

unsafe fn sys_accounting(a0: usize, a1: usize, a2: usize, a3: usize, a4: usize) -> isize {
    if (a0 | a1 | a2 | a3 | a4) != 0 { return ERR_INVAL; }
    let mut tasks = 0usize;
    for t in TASKS.iter() { if !matches!(t.state, TaskState::Unused) { tasks += 1; } }
    let endpoints = ENDPOINTS.iter().filter(|e| e.used).count();
    let notifications = NOTIFICATIONS.iter().filter(|n| n.used).count();
    let spaces = ADDRESS_SPACES.iter().filter(|a| a.used).count();
    let mut frames = 0usize;
    let mut arena = 0usize;
    for i in 0..ARENA_PAGES {
        if PAGE_USED[i] {
            arena += 1;
            if PAGE_IS_FRAME[i] { frames += 1; }
        }
    }
    // Each count fits in one byte (MAX_TASKS 16, MAX_ENDPOINTS/NOTIFICATIONS 32,
    // MAX_AS 24, ARENA_PAGES 512). Packing cannot overlap or overflow.
    ((tasks as u64) | ((endpoints as u64) << 8) | ((notifications as u64) << 16)
        | ((spaces as u64) << 24) | ((frames as u64) << 32) | ((arena as u64) << 40)) as isize
}

/// Dispatch a syscall. Called with KERNEL_LOCK held; `cur` is Running on `hart`.
pub unsafe fn sys_dispatch(
    cur: usize,
    hart: usize,
    n: usize,
    a0: usize,
    a1: usize,
    a2: usize,
    a3: usize,
    a4: usize,
) -> isize {
    match n {
        SYS_LOG => sys_log(cur, a0, a1),
        SYS_EXIT => sys_exit(cur, a0),
        SYS_YIELD => sys_yield(cur),
        SYS_HARTID => hart as isize,
        SYS_ENDPOINT => sys_endpoint(cur, a0),
        SYS_DERIVE => sys_derive(cur, a0, a1),
        SYS_CAP_DELETE => sys_cap_delete(cur, a0),
        SYS_REVOKE => sys_revoke(cur, a0),
        SYS_CAP_GRANT => sys_cap_grant(cur, a0, a1, a2, a3),
        SYS_AS_CREATE => sys_as_create(cur, a0),
        SYS_FRAME_ALLOC => sys_frame_alloc(cur, a0),
        SYS_FRAME_WRITE => sys_frame_write(cur, a0, a1, a2, a3),
        SYS_FRAME_DONATE => sys_frame_donate(cur, a0),
        SYS_MAP => sys_map(cur, hart, a0, a1, a2, a3),
        SYS_UNMAP => sys_unmap(cur, hart, a0, a1),
        SYS_PROTECT => sys_protect(cur, hart, a0, a1, a2),
        SYS_TASK_CREATE => sys_task_create(cur, a0, a1, a2, a3, a4),
        SYS_TASK_START => sys_task_start(cur, a0),
        SYS_TASK_WAIT => sys_task_wait(cur, a0, a1),
        SYS_TASK_KILL => sys_task_kill(cur, a0),
        SYS_NOTIFY_CREATE => sys_notify_create(cur, a0),
        SYS_NOTIFY_SIGNAL => sys_notify_signal(cur, a0, a1),
        SYS_NOTIFY_WAIT => sys_notify_wait(cur, a0, a1, u64::MAX, 0),
        SYS_NOTIFY_WAIT_MASK => sys_notify_wait(cur, a0, a1, a2 as u64, a3),
        SYS_NOTIFY_POLL => {
            if a3 != 0 {
                ERR_INVAL
            } else {
                sys_notify_wait(cur, a0, a1, a2 as u64, 1)
            }
        }
        SYS_IRQ_CREATE => sys_irq_create(cur, a0, a1),
        SYS_NOTIFY_ACK => sys_notify_ack(cur, a0),
        SYS_SEND => sys_send(cur, a0, a1),
        SYS_RECV => sys_recv(cur, a0, a1, false),
        SYS_NB_RECV => sys_recv(cur, a0, a1, true),
        SYS_CALL => sys_call(cur, a0, a1, a2),
        SYS_RECV_REPLY => sys_recv_reply(cur, a0, a1, a2),
        SYS_REPLY => sys_reply(cur, a0, a1),
        SYS_CAP_SEND => sys_send_caps(cur, a0, a1, a2, a3),
        SYS_CAP_SEND_TAGGED => sys_send_caps_tagged(cur, a0, a1, a2, a3),
        SYS_RECV_CAPS => sys_recv_caps(cur, a0, a1, a2, a3),
        SYS_MMIO_CREATE => sys_mmio_create(cur, a0, a1, a2),
        SYS_MMIO_MAP => sys_mmio_map(cur, hart, a0, a1, a2, a3),
        SYS_RDTIME => crate::memory::read_time() as isize,
        SYS_CAP_RESOLVE => sys_cap_resolve(cur, a0),
        SYS_SCHED_POLICY => sys_sched_policy(cur, a0, a1),
        SYS_TASK_PRIORITY => sys_task_priority(cur, a0, a1),
        SYS_TASK_AFFINITY => sys_task_affinity(cur, a0, a1),
        SYS_ACCOUNTING => sys_accounting(a0, a1, a2, a3, a4),
        #[cfg(aista_fault_suite)]
        SYS_TEST_FAULT if a0 == 0 && a1 == 0 && a2 == 0 && a3 == 0 && a4 == 0 => {
            INJECT_USER_COPY.store(1, core::sync::atomic::Ordering::SeqCst);
            0
        }
        _ => ERR_NOSYS,
    }
}
