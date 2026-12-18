//! CPU-bound user task. It never makes a syscall until its busy loop ends, so
//! observing it interleaved with another spinner proves timer preemption.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use common::{exit, log, log_dec};
use core::arch::asm;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("spinner: panic\n");
    exit(99)
}

#[inline(never)]
fn busy(iterations: usize) {
    let n = iterations;
    unsafe {
        asm!(
            "2:",
            "addi {n}, {n}, -1",
            "bnez {n}, 2b",
            n = inout(reg) n => _,
            options(nomem, nostack)
        );
    }
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    log("spinner: start arg=");
    log_dec(arg);
    log("\n");
    busy(arg);
    log("spinner: done arg=");
    log_dec(arg);
    log("\n");
    exit(0)
}
