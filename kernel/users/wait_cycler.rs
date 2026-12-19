//! Two tasks each hold a TCTL capability for the other. The first WAIT blocks;
//! the second must reject the cycle without changing its Running state or
//! corrupting the first waiter. The rejected task exits 77, which wakes the
//! first through normal task-exit status delivery.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("wait_cycler: panic\n");
    exit(99)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    let mut status = 0u64;
    let rc = syscall(SYS_TASK_WAIT, 0, &mut status as *mut u64 as usize, 0, 0);
    log("wait_cycler: rc="); log_dec(rc as isize as usize); log("\n");
    if rc == ERR_BUSY {
        exit(77);
    }
    if rc == 0 {
        // We were the first waiter; normal exit delivery must report the
        // rejected second waiter's status.
        exit((status & 0xffff_ffff) as usize);
    }
    exit(88)
}
