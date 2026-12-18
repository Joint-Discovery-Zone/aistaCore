//! aistaCore QEMU/RV64 syscall ABI, version 1.
//!
//! The kernel copies user arguments into its own structures. Every pointer is
//! validated against the calling task's page table before a single byte is read
//! or written. There is no shared memory between user tasks.
#![no_std]
#![allow(dead_code)]

/// Resource right: may enqueue a 32-byte message on the endpoint.
pub const RIGHT_SEND: usize = 1;
/// Resource right: may dequeue a 32-byte message from the endpoint.
pub const RIGHT_RECV: usize = 2;
/// Fixed message size. Words are carried as four native-endian `u64` values.
pub const MESSAGE_SIZE: usize = 32;

/// a7 values: the only S-mode entry from U-mode is `ecall`.
pub const SYS_LOG: usize = 1;
pub const SYS_EXIT: usize = 2;
pub const SYS_YIELD: usize = 3;
pub const SYS_ENDPOINT: usize = 4;
pub const SYS_DERIVE: usize = 5;
pub const SYS_SPAWN: usize = 6;
pub const SYS_SEND: usize = 7;
pub const SYS_RECV: usize = 8;
pub const SYS_NB_RECV: usize = 9;
/// Return the physical hart id executing the calling task (0-based).
pub const SYS_HARTID: usize = 10;

/// User image selectors accepted by `SYS_SPAWN`. Image 0 is the boot init.
pub const IMAGE_INIT: usize = 0;
pub const IMAGE_ECHO: usize = 1;
pub const IMAGE_PROBE: usize = 2;
/// `SYS_SPAWN` cap arguments use this value to mean "no capability".
pub const NO_CAP: usize = usize::MAX;

/// Error values returned as negative `isize` in a0.
pub const ERR_PERM: isize = -1;
pub const ERR_NOENT: isize = -3;
pub const ERR_AGAIN: isize = -11;
pub const ERR_NOMEM: isize = -12;
pub const ERR_FAULT: isize = -14;
pub const ERR_BUSY: isize = -16;
pub const ERR_BADF: isize = -9;
pub const ERR_INVAL: isize = -22;
pub const ERR_NOSYS: isize = -38;

/// User virtual addresses used by the image layout. User code is linked at
/// `CODE_BASE`; the kernel maps only the pages that hold the image there.
pub const CODE_BASE: usize = 0x4000_0000;
/// Four writable stack pages below this top address.
pub const STACK_TOP: usize = 0x5000_0000;
/// A deliberately unavailable kernel address, used by the fault probe.
pub const KERNEL_PROBE_ADDR: usize = 0x8020_0000;
/// Magic first word sent by init to ask echo to exit cleanly.
pub const SHUTDOWN_MAGIC: u64 = 0x4e57_4f44_5455_4853; // little-endian bytes "SHUTDOWN"
