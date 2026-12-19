//! A deliberately unsafe U-mode task used to demonstrate hardware isolation.
//!
//! arg 0: load from a kernel-only page (U bit clear) -> load page fault.
//! arg 1: store into this task's own RX code page -> store page fault.
//! The task is expected never to reach its final log/exit path.
#![no_std]
#![no_main]

#[path = "../../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log};
use core::arch::asm;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("probe: panic\n");
    exit(99)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    if arg == 0 {
        let value: usize;
        unsafe {
            asm!(
                "ld {value}, 0({ptr})",
                ptr = in(reg) KERNEL_PROBE_ADDR,
                value = out(reg) value,
                options(nostack)
            );
        }
        // Only the S-mode kernel log is allowed to report an unexpected value.
        if value == 0xDEAD_BEEF {
            log("probe: impossible result\n");
        }
    } else {
        let addr = CODE_BASE;
        unsafe {
            asm!(
                "sd {value}, 0({ptr})",
                ptr = in(reg) addr,
                value = in(reg) 0x1234usize,
                options(nostack)
            );
        }
    }
    log("probe: survived an illegal access\n");
    exit(42)
}
