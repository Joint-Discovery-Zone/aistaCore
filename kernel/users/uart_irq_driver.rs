//! Interrupt-driven UART driver running in U-mode. Its only device authority
//! is the MMIO page mapped by init; its only interrupt authority is a writable
//! and acknowledgeable notification capability granted at slot 0.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use common::{exit, log, log_dec, syscall};
use aista_abi::*;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("uart_irq_driver: panic\n");
    exit(99)
}

const UART: usize = 0x3000_0000;
const NOTIFY: usize = 0;
const UART_IRQ_BIT: u64 = 1 << 10;

unsafe fn must_zero(rc: isize, what: &str) {
    if rc != 0 {
        log("uart_irq_driver: failed ");
        log(what);
        log(" rc=");
        log_dec(rc as usize);
        log("\n");
        exit(2);
    }
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    if arg == 2 {
        // Deterministic blocked-driver fixture: no device interrupt is armed;
        // init kills this task while it waits on the delegated notification.
        let mut word = 0u64;
        let ptr = &mut word as *mut u64 as usize;
        let _ = syscall(SYS_NOTIFY_WAIT, NOTIFY, ptr, u64::MAX as usize, 0);
        exit(5);
    }
    let text: &[u8] = if arg == 1 {
        b"aista: user-irq-uart-restarted\n"
    } else {
        b"aista: user-irq-uart-ok\n"
    };
    let mut word = 0u64;
    // Seed the transmitter with the first byte, then enable the THRE interrupt
    // in IER (offset 1). The 16550 raises it when that byte moves out of THR.
    // Every subsequent byte is written only after a delegated IRQ wakeup.
    unsafe {
        core::ptr::write_volatile(UART as *mut u8, text[0]);
        core::ptr::write_volatile((UART + 1) as *mut u8, 0x02);
    }
    let mut index = 1usize;
    while index < text.len() {
        // Block in the kernel until PLIC delegates UART source 10 to our
        // bound notification. This is the interrupt path, not a device poll.
        let ptr = &mut word as *mut u64 as usize;
        unsafe {
            must_zero(syscall(SYS_NOTIFY_WAIT, NOTIFY, ptr, u64::MAX as usize, 0), "wait");
        }
        if word & UART_IRQ_BIT == 0 {
            exit(3);
        }
        // THRE must be set before a byte may be written to THR (offset 0).
        while unsafe { core::ptr::read_volatile((UART + 5) as *const u8) } & 0x20 == 0 {
            core::hint::spin_loop();
        }
        unsafe { core::ptr::write_volatile(UART as *mut u8, text[index]) };
        index += 1;
        if index == text.len() {
            // Quiesce the device before the final acknowledge so exiting the
            // driver cannot leave a self-retriggering output interrupt.
            unsafe { core::ptr::write_volatile((UART + 1) as *mut u8, 0) };
        }
        unsafe {
            must_zero(syscall(SYS_NOTIFY_ACK, NOTIFY, 0, 0, 0), "ack");
        }
    }
    exit(0)
}
