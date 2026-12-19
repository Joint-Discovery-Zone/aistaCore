//! Blocking call client used to verify cancellation of a pending call.
//! Handle 0 is a send-only endpoint capability; arg is echoed in the request.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("caller: panic\n");
    exit(99)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    let mut request = [arg as u64, 0, 0, 0];
    let mut answer = [0u64; 4];
    let rc = syscall(
        SYS_CALL,
        0,
        request.as_mut_ptr() as usize,
        answer.as_mut_ptr() as usize,
        0,
    );
    log("caller: unexpectedly resumed rc=");
    log_dec(rc as usize);
    log("\n");
    exit(1)
}
