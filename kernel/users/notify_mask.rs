//! Notification waiter with an explicit consumption mask.
//! Handle 0 is a notification capability; `arg` is the requested bit mask.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("notify_mask: panic\n");
    exit(99)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    let mut word = 0u64;
    let rc = syscall(
        SYS_NOTIFY_WAIT_MASK,
        0,
        &mut word as *mut u64 as usize,
        arg,
        0,
    );
    if rc != 0 {
        log("notify_mask: wait failed\n");
        exit(2);
    }
    if word != arg as u64 {
        log("notify_mask: wrong bits=");
        log_dec(word as usize);
        log("\n");
        exit(3);
    }
    exit(0)
}
