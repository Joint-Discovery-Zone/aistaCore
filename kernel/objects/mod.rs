//! Kernel object model shared by capability, task, IPC, notification, IRQ and
//! address-space mechanisms.
//!
//! Types and state ownership:
//! - `capability`: capability table, derivation, grant, revocation and stamps
//! - `task`: task table, wait queues, lifecycle and scheduling states
//! - `ipc`: endpoints and synchronous message transfer
//! - `notify`: notification objects and waiting
//! - `irq`: PLIC interrupt delegation
//! - `space`: address-space objects, frames and user mappings
//! - `syscall`: syscall dispatch
//!
//! All mutation happens with `KERNEL_LOCK` held; `sys_log` drops it only while
//! emitting bytes under `CONSOLE_LOCK`.
#![allow(static_mut_refs)]

use crate::*;
use aista_abi::*;

mod capability;
mod ipc;
mod irq;
mod notify;
mod space;
mod syscall;
mod task;

pub(crate) use capability::*;
pub(crate) use ipc::*;
pub(crate) use irq::*;
pub(crate) use notify::*;
pub(crate) use space::*;
pub(crate) use syscall::*;
pub(crate) use task::*;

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

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Message {
    pub bytes: [u8; MESSAGE_SIZE],
}
pub const EMPTY_MSG: Message = Message { bytes: [0; MESSAGE_SIZE] };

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
    pub log_bytes: u32,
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
    log_bytes: 0,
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
    pub owner: u16,
}
pub const EMPTY_AS: AddressSpace = AddressSpace {
    used: false,
    gen: 0,
    refs: 0,
    root: 0,
    owner: NO_OBJ,
};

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


// ---------------------------------------------------------------------------
// Object reference counting. Each live cap owns one reference. Tasks also
// have one scheduler reference; blocked waiters own a wait reference.
// ---------------------------------------------------------------------------

pub unsafe fn obj_ref_inc(kind: u8, idx: usize) -> bool {
    match kind {
        KIND_AUTHORITY => true,
        KIND_ENDPOINT => {
            if idx >= MAX_ENDPOINTS || !(*endpoint_ptr(idx)).used {
                return false;
            }
            let Some(next) = (*endpoint_ptr(idx)).refs.checked_add(1) else {
                return false;
            };
            (*endpoint_ptr(idx)).refs = next;
            true
        }
        KIND_NOTIFICATION => {
            if idx >= MAX_NOTIFICATIONS || !(*notification_ptr(idx)).used {
                return false;
            }
            let Some(next) = (*notification_ptr(idx)).refs.checked_add(1) else {
                return false;
            };
            (*notification_ptr(idx)).refs = next;
            true
        }
        KIND_AS => {
            if idx >= MAX_AS || !(*as_ptr(idx)).used {
                return false;
            }
            let Some(next) = (*as_ptr(idx)).refs.checked_add(1) else {
                return false;
            };
            (*as_ptr(idx)).refs = next;
            true
        }
        KIND_TASK => {
            if idx >= MAX_TASKS || (*task_ptr(idx)).state == TaskState::Unused {
                return false;
            }
            let Some(next) = (*task_ptr(idx)).refs.checked_add(1) else {
                return false;
            };
            (*task_ptr(idx)).refs = next;
            true
        }
        KIND_FRAME => frame_ref_inc(idx),
        _ => false,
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
                if a.owner != NO_OBJ {
                    panic!("address space finalized while attached");
                }
                let root = a.root;
                a.used = false;
                a.gen = next_gen16(a.gen);
                a.root = 0;
                if root != 0 {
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
                t.log_bytes = 0;
            }
        }
        KIND_FRAME => frame_ref_dec(idx),
        _ => panic!("obj_ref_dec: bad kind"),
    }
}

