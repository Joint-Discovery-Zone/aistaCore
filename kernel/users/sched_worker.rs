//! Cooperative ordering probe for the scheduler-policy acceptance test.
//! It resolves its sole notification capability at runtime, signals bit 0,
//! and exits. The init task decides when it is allowed to be scheduled.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, syscall};
use core::arch::asm;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! { exit(99) }

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    if arg != 0 {
        // Guard workload: keeps an idle physical hart occupied with a task
        // above the low-priority probe while init checks scheduling order.
        let mut n = arg;
        unsafe { asm!("2:", "addi {n}, {n}, -1", "bnez {n}, 2b", n = inout(reg) n => _, options(nomem, nostack)); }
        exit(0)
    }
    let handle = syscall(SYS_CAP_RESOLVE, 0, 0, 0, 0);
    if handle < 0 { exit(1); }
    if syscall(SYS_NOTIFY_SIGNAL, handle as usize, 1, 0, 0) != 0 { exit(2); }
    exit(0)
}
