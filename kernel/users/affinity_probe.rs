//! Probe task for `SYS_TASK_AFFINITY` and forced live migration verification.
//!
//! - `arg == 0`: observe current hart across 256 yields and exit with bitmask of
//!   observed harts (for pinned-hart verification: single bit expected).
//! - `arg == 1`: signal notification slot 0 bit 1 once on initial hart, then
//!   spin checking `SYS_HARTID` until `hart != initial`, signal bit 2 with new
//!   hart observed, and exit with `(initial << 8) | new_hart`.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    exit(99)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    // Low 8 bits: mode (0 = pinned verify, 1 = wait for forced live migration).
    // Bits 8..15: expected hart mask for mode 0.
    let mode = arg & 0xff;
    let expected = (arg >> 8) & 0xff;
    if mode == 0 {
        let mut mask = 0usize;
        for _ in 0..256 {
            let h = syscall(SYS_HARTID, 0, 0, 0, 0) as usize;
            if h >= 4 {
                exit(90);
            }
            mask |= 1usize << h;
            let _ = syscall(SYS_YIELD, 0, 0, 0, 0);
        }
        if expected != 0 && mask != expected {
            exit(92);
        }
        exit(0)
    }
    let start_hart = syscall(SYS_HARTID, 0, 0, 0, 0) as usize;
    if syscall(SYS_NOTIFY_SIGNAL, 0, 1, 0, 0) != 0 {
        exit(91);
    }
    loop {
        let now = syscall(SYS_HARTID, 0, 0, 0, 0) as usize;
        if now != start_hart {
            let _ = syscall(SYS_NOTIFY_SIGNAL, 0, 2, 0, 0);
            if expected != 0 && (1usize << now) != expected {
                exit(93);
            }
            exit(0)
        }
        let _ = syscall(SYS_YIELD, 0, 0, 0, 0);
    }
}
