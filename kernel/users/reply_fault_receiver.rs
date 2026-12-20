//! Receiver that parks in SYS_RECV_REPLY on a reply buffer supplied by init.
//! Init unmaps that buffer before issuing SYS_CALL, so direct delivery must
//! fail its user copy and retire the receiver with a fault status. Returning
//! from the receive syscall is therefore a test failure.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! { exit(99) }

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(reply_buf: usize) -> ! {
    let _ = syscall(SYS_RECV_REPLY, 0, reply_buf, 12, 0);
    exit(3)
}
