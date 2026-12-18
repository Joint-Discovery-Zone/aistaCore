//! Notification receiver used to test blocking, kill cleanup and revocation.
//! Handle 0 is a notification capability granted by init.
//! arg 0: wait for a word, log it and exit 0.
//! arg 1: after being woken, verify that handle 0 was revoked (ERR_BADF).
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("waiter: panic\n");
    exit(99)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    log("waiter: waiting\n");
    let mut word = 0u64;
    let rc = syscall(SYS_NOTIFY_WAIT, 0, &mut word as *mut u64 as usize, 0, 0);
    if arg == 1 && rc == ERR_BADF {
        // The revoker may run before this task enters its first wait. In that
        // case the stale handle must be rejected immediately instead of
        // blocking; both interleavings exercise the revoked-cap check.
        log("waiter: revoked cap rejected\n");
        exit(0);
    }
    if rc != 0 {
        log("waiter: wait failed\n");
        exit(2);
    }
    log("waiter: woken word=");
    log_dec(word as usize);
    log("\n");
    if arg == 1 {
        let rc = syscall(SYS_NOTIFY_WAIT, 0, &mut word as *mut u64 as usize, 0, 0);
        if rc != ERR_BADF {
            log("waiter: revoked cap unexpectedly accepted\n");
            exit(3);
        }
        log("waiter: revoked cap rejected\n");
    }
    exit(0)
}
