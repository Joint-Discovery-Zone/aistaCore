//! Minimal initial U-mode task.
//!
//! Boot policy and the acceptance suite live under `kernel/tests/`; the kernel
//! itself only embeds this initial image.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

#[path = "../tests/acceptance.rs"]
mod acceptance;

use common::{exit, log};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("init: panic\n");
    exit(99)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    acceptance::run()
}
