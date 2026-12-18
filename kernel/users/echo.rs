//! Minimal echo server in U-mode.
//!
//! Its capability table contains only slot 0 (receive on the request endpoint)
//! and slot 1 (send on the reply endpoint). It cannot address init's memory.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("echo: panic");
    exit(99)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    let mut request = [0u64; 4];
    let mut logged = false;
    loop {
        let rc = syscall(SYS_RECV, 0, request.as_mut_ptr() as usize, 0, 0);
        if rc != 0 {
            log("echo: receive failed\n");
            exit(2);
        }
        if request[0] == SHUTDOWN_MAGIC {
            log("echo: shutdown received\n");
            exit(0);
        }
        let reply = [
            request[0],
            request[1] ^ 0xFFFF_FFFF,
            request[2].wrapping_add(request[0]),
            request[3] ^ 0xa5a5_5a5a_a5a5_5a5a,
        ];
        let rc = syscall(SYS_SEND, 1, reply.as_ptr() as usize, 0, 0);
        if rc != 0 {
            log("echo: send failed\n");
            exit(3);
        }
        if !logged {
            let hart = syscall(SYS_HARTID, 0, 0, 0, 0);
            log("echo: first reply sent on hart ");
            log_dec(hart as usize);
            log("\n");
            logged = true;
        }
    }
}
