//! Minimal genuine U-mode device driver: poll the 16550 line-status register
//! and transmit one marker through a capability-mapped UART MMIO page.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use common::{exit, log};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("uart_driver: panic\n");
    exit(99)
}

const UART: usize = 0x3000_0000;

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    for &byte in b"aista: user-mmio-uart-ok\n" {
        // LSR bit 5: transmitter holding register empty.
        while unsafe { core::ptr::read_volatile((UART + 5) as *const u8) } & 0x20 == 0 {
            core::hint::spin_loop();
        }
        unsafe { core::ptr::write_volatile(UART as *mut u8, byte) };
    }
    exit(0)
}
