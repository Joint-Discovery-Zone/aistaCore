//! aistaCore QEMU/RV64 syscall ABI, version 2.
//!
//! The kernel owns only mechanisms: address spaces, physical frames, tasks,
//! synchronous endpoints, notifications, IRQ delegation and capabilities.
//! Loading programs, choosing memory layouts and defining services belong to
//! user mode. Every user pointer is translated and rights-checked in S-mode.
#![no_std]
#![allow(dead_code)]

/// Frozen ABI v1.0.0 version identifier (`major << 16 | minor << 8 | patch`).
pub const ABI_VERSION: usize = 0x0001_0000;

/// Capability rights. A capability may only be derived with a subset of its
/// rights, and every operation checks the rights it requires.
pub const RIGHT_SEND: usize = 1 << 0;
pub const RIGHT_RECV: usize = 1 << 1;
pub const RIGHT_NOTIFY: usize = 1 << 2;
pub const RIGHT_WAIT: usize = 1 << 3;
pub const RIGHT_MAP: usize = 1 << 4;
pub const RIGHT_UNMAP: usize = 1 << 5;
pub const RIGHT_PROTECT: usize = 1 << 6;
pub const RIGHT_GRANT: usize = 1 << 7;
pub const RIGHT_TCTL: usize = 1 << 8;
pub const RIGHT_READ: usize = 1 << 9;
pub const RIGHT_WRITE: usize = 1 << 10;
pub const RIGHT_EXEC: usize = 1 << 11;
pub const RIGHT_ALLOC_AS: usize = 1 << 12;
pub const RIGHT_ALLOC_TASK: usize = 1 << 13;
pub const RIGHT_ALLOC_FRAME: usize = 1 << 14;
pub const RIGHT_ALLOC_IPC: usize = 1 << 15;
pub const RIGHT_ALLOC_IRQ: usize = 1 << 16;
pub const RIGHT_DONATE: usize = 1 << 17;
pub const RIGHT_ALLOC_MMIO: usize = 1 << 18;
pub const RIGHT_RETYPE: usize = 1 << 19;
pub const RIGHT_ALLOC_UNTYPED: usize = 1 << 20;
pub const RIGHT_DMA: usize = 1 << 21;

/// All administrative rights carried by the bootstrap authority capability.
pub const RIGHT_AUTH_ALL: usize = RIGHT_ALLOC_AS
    | RIGHT_ALLOC_TASK
    | RIGHT_ALLOC_FRAME
    | RIGHT_ALLOC_IPC
    | RIGHT_ALLOC_IRQ
    | RIGHT_ALLOC_MMIO
    | RIGHT_ALLOC_UNTYPED
    | RIGHT_DMA;

/// Public object kind identifiers accepted by `SYS_UNTYPED_RETYPE`.
pub const OBJ_ENDPOINT: usize = 2;
pub const OBJ_NOTIFICATION: usize = 3;
pub const OBJ_AS: usize = 4;
pub const OBJ_FRAME: usize = 6;
pub const OBJ_UNTYPED: usize = 9;

/// Page protection bits use the same numerical values as Frame rights.
pub const PROT_READ: usize = RIGHT_READ;
pub const PROT_WRITE: usize = RIGHT_WRITE;
pub const PROT_EXEC: usize = RIGHT_EXEC;

/// Fixed message size. Words are carried as four native-endian `u64` values.
pub const MESSAGE_SIZE: usize = 32;

/// a7 values: the only S-mode entry from U-mode is `ecall`.
pub const SYS_LOG: usize = 1;
pub const SYS_EXIT: usize = 2;
pub const SYS_YIELD: usize = 3;
pub const SYS_ENDPOINT: usize = 4;
pub const SYS_DERIVE: usize = 5;
pub const SYS_SEND: usize = 7;
pub const SYS_RECV: usize = 8;
pub const SYS_NB_RECV: usize = 9;
/// Return the physical hart id executing the calling task (0-based).
pub const SYS_HARTID: usize = 10;
pub const SYS_CAP_DELETE: usize = 11;
pub const SYS_REVOKE: usize = 12;
pub const SYS_CAP_GRANT: usize = 13;
pub const SYS_AS_CREATE: usize = 14;
pub const SYS_FRAME_ALLOC: usize = 15;
pub const SYS_FRAME_WRITE: usize = 16;
pub const SYS_MAP: usize = 17;
pub const SYS_UNMAP: usize = 18;
pub const SYS_PROTECT: usize = 19;
pub const SYS_TASK_CREATE: usize = 20;
pub const SYS_TASK_START: usize = 21;
pub const SYS_TASK_WAIT: usize = 22;
pub const SYS_TASK_KILL: usize = 23;
pub const SYS_NOTIFY_CREATE: usize = 24;
pub const SYS_NOTIFY_SIGNAL: usize = 25;
pub const SYS_NOTIFY_WAIT: usize = 26;
pub const SYS_IRQ_CREATE: usize = 27;
pub const SYS_NOTIFY_ACK: usize = 28;
/// Wait for `a2` bits on a notification; `a3` is 0 (block) or 1 (poll).
pub const SYS_NOTIFY_WAIT_MASK: usize = 29;
/// Poll for any of `a2` bits, equivalent to WAIT_MASK with flags=1.
pub const SYS_NOTIFY_POLL: usize = 30;
/// Send a request and block until its one-shot Reply capability is used:
/// a0 endpoint, a1 request pointer, a2 reply destination pointer.
pub const SYS_CALL: usize = 31;
/// Receive a message; a2 selects a free local capability slot that receives
/// the Reply capability for a call message. Returns the slot (or 0 for a
/// normal message).
pub const SYS_RECV_REPLY: usize = 32;
/// Reply exactly once using a Reply capability: a0 reply handle, a1 data.
/// The capability is consumed whether the pending caller still exists or not.
pub const SYS_REPLY: usize = 33;
pub const SYS_CAP_SEND: usize = 34;
pub const SYS_RECV_CAPS: usize = 35;
pub const SYS_FRAME_DONATE: usize = 36;
/// Create a device-MMIO capability: a0 authority, a1 physical page base, a2 pages.
pub const SYS_MMIO_CREATE: usize = 37;
/// Map a device-MMIO capability into an address space: a0 AS, a1 MMIO, a2 VA, a3 prot.
pub const SYS_MMIO_MAP: usize = 38;
/// Read the monotonic virtual timebase (64-bit ticks). Takes no arguments and
/// has no side effects; benchmark clients pair it with ordinary syscalls.
pub const SYS_RDTIME: usize = 39;
/// Test-build only: arm one deterministic userspace copy fault (0 to arm).
/// Kernels without `aista_fault_suite` return `ERR_NOSYS`.
pub const SYS_TEST_FAULT: usize = 40;
/// Resolve a non-empty local slot to a fresh generation-tagged handle.
/// `a0` is the slot/index; deleting/reusing a slot still invalidates old tags.
pub const SYS_CAP_RESOLVE: usize = 41;
/// Nonblocking transfer of one or more generation-tagged capabilities.
/// Arguments match SYS_CAP_SEND except a2 points to little-endian u64 handles.
pub const SYS_CAP_SEND_TAGGED: usize = 42;
/// Select the kernel scheduling policy with an authority carrying
/// RIGHT_ALLOC_TASK: a1=0 round-robin (default), a1=1 fixed priority.
pub const SYS_SCHED_POLICY: usize = 43;
/// Assign a fixed scheduling priority 0..=7 to a live TCB using RIGHT_TCTL.
pub const SYS_TASK_PRIORITY: usize = 44;
/// Read-only snapshot of fixed-pool occupancy; all arguments must be zero.
/// Packed little-endian bytes: tasks, endpoints, notifications, address spaces,
/// frames in use, arena pages in use, then zero padding.
pub const SYS_ACCOUNTING: usize = 45;
/// Create a user-managed Untyped memory capability owning `a1` contiguous
/// physical pages (1..=64) using an authority with RIGHT_ALLOC_UNTYPED.
pub const SYS_UNTYPED_CREATE: usize = 46;
/// Retype pages from an Untyped capability (`a0`) carrying RIGHT_RETYPE into
/// `a1` (`OBJ_FRAME`, `OBJ_UNTYPED`, `OBJ_ENDPOINT`, `OBJ_NOTIFICATION`, `OBJ_AS`);
/// `a2` is sub-page count for `OBJ_UNTYPED` and must be 0 for other kinds.
pub const SYS_UNTYPED_RETYPE: usize = 47;
/// Copy full structured kernel memory & object accounting (`AccountingInfo`,
/// 128 bytes) into verified user buffer `a0` with exact length `a1`.
pub const SYS_ACCOUNTING_INFO: usize = 48;
/// Set allowed physical hart bitmask for a live TCB (`a0` with RIGHT_TCTL).
/// `a1 == 0` allows any online hart; nonzero masks must intersect online harts
/// and trigger an IPI forced migration if the task is running on another hart.
pub const SYS_TASK_AFFINITY: usize = 49;
/// Query the physical DMA bus address of a pinned Frame capability (`a1`,
/// requiring PROT_READ|PROT_WRITE) using an authority (`a0`) carrying RIGHT_DMA.
/// Ordinary unprivileged tasks never hold RIGHT_DMA and never observe PPNs.
pub const SYS_FRAME_DMA_ADDR: usize = 50;

/// Structured full-kernel resource and memory accounting returned by
/// `SYS_ACCOUNTING_INFO`. Covers every object pool, page table, user frame,
/// donation bank, untyped reservation, and static kernel/hart-stack footprint.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountingInfo {
    pub abi_version: u64,
    pub tasks_used: u64,
    pub tasks_max: u64,
    pub endpoints_used: u64,
    pub notifications_used: u64,
    pub as_used: u64,
    pub replies_used: u64,
    pub mmios_used: u64,
    pub untyped_used: u64,
    pub arena_pages_used: u64,
    pub arena_pages_total: u64,
    pub user_frames_used: u64,
    pub pt_pages_used: u64,
    pub banked_frames: u64,
    pub untyped_pages_reserved: u64,
    pub kernel_static_bytes: u64,
}

pub const ACCOUNTING_INFO_SIZE: usize = core::mem::size_of::<AccountingInfo>();
const _: () = assert!(ACCOUNTING_INFO_SIZE == 128);

/// Error values returned as negative `isize` in a0.
pub const ERR_PERM: isize = -1;
pub const ERR_NOENT: isize = -3;
pub const ERR_BADF: isize = -9;
pub const ERR_AGAIN: isize = -11;
pub const ERR_NOMEM: isize = -12;
pub const ERR_FAULT: isize = -14;
pub const ERR_BUSY: isize = -16;
pub const ERR_INVAL: isize = -22;
pub const ERR_NOSYS: isize = -38;

/// User virtual addresses used by the demo layout. The kernel does not impose
/// this layout: init chooses it when it creates address spaces and frames.
pub const CODE_BASE: usize = 0x4000_0000;
pub const STACK_TOP: usize = 0x5000_0000;
pub const KERNEL_PROBE_ADDR: usize = 0x8020_0000;
pub const SHUTDOWN_MAGIC: u64 = 0x4e57_4f44_5455_4853; // "SHUTDOWN" LE
pub const CAPCHECK_MAGIC: u64 = 0x4341_5043_484b_0001;

/// Task termination status, copied to the parent by `SYS_TASK_WAIT`.
pub const STATUS_KIND_SHIFT: u32 = 32;
pub const STATUS_EXITED: u64 = 0;
pub const STATUS_FAULTED: u64 = 1;
pub const STATUS_KILLED: u64 = 2;

pub fn status_exit(code: usize) -> u64 {
    (code as u64) & 0xffff_ffff
}
pub fn status_fault(cause: usize) -> u64 {
    (STATUS_FAULTED << STATUS_KIND_SHIFT) | (cause as u64 & 0xffff_ffff)
}
pub fn status_killed() -> u64 {
    STATUS_KILLED << STATUS_KIND_SHIFT
}
pub fn status_kind(status: u64) -> u64 {
    status >> STATUS_KIND_SHIFT
}
