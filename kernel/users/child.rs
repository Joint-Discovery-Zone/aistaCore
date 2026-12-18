//! Tiny generic task payload loaded by user-mode init from an embedded image.
//! arg 0: exit silently with 0 (used by lifecycle stress).
//! otherwise: log and exit with arg & 0x3f (used to verify exit-code delivery).
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use common::{exit, log};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("child: panic\n");
    exit(99)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    if arg != 0 {
        log("child: running arg=");
        common::log_dec(arg);
        log("\n");
    }
    exit(arg & 0x3f)
}
