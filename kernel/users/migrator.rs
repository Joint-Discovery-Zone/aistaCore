//! Cooperative migration probe, built into an opt-in kernel test configuration.
//! Yielding makes this task Ready; another idle hart may then dispatch it.
//! Exit status is the bitmask of physical harts observed while running.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! { exit(99) }

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    let mut seen = 0usize;
    let mut i = 0usize;
    while i < arg {
        let hart = syscall(SYS_HARTID, 0, 0, 0, 0) & 7;
        seen |= 1usize << hart;
        syscall(SYS_YIELD, 0, 0, 0, 0);
        i += 1;
    }
    log("migrator: harts mask=");
    log_dec(seen);
    log("\n");
    exit(seen)
}
