//! Remote-hart stale-translation probe. init maps the shared VA read/write
//! and grants notification handle 0 (RIGHT_NOTIFY). The task signals once,
//! then repeatedly accesses the VA. After init downgrades or unmaps it, the
//! next access must fault on whichever hart the task is running.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("tlb_toucher: panic\n");
    exit(99)
}

const VA_SHARED: usize = 0x5000_0000;

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    log("tlb_toucher: access mode=");
    log_dec(arg);
    log(" hart=");
    log_dec(syscall(SYS_HARTID, 0, 0, 0, 0) as usize);
    log("\n");
    if syscall(SYS_NOTIFY_SIGNAL, 0, 1, 0, 0) != 0 {
        exit(2);
    }
    if arg == 0 {
        let mut value = 0x1000u64;
        loop {
            unsafe { core::ptr::write_volatile(VA_SHARED as *mut u64, value) };
            value = value.wrapping_add(1);
        }
    } else {
        loop {
            // Volatile read cannot be optimized away; if the VA is unmapped
            // the task can only leave this loop through a hardware fault.
            let _ = unsafe { core::ptr::read_volatile(VA_SHARED as *const u64) };
        }
    }
}
