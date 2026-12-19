//! Interrupt-driven UART receive path in U-mode. This task has only the UART
//! MMIO mapping and a waitable notification for PLIC source 10; it cannot
//! install an IRQ handler or receive host input through an ordinary syscall.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use common::{exit, log, log_dec, syscall};
use aista_abi::*;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("uart_rx_driver: panic\n");
    exit(99)
}

const UART: usize = 0x3000_0000;
const NOTIFY: usize = 0;
const UART_IRQ_BIT: u64 = 1 << 10;
const PAYLOAD_LEN: usize = 13;

fn rd(offset: usize) -> u8 {
    unsafe { core::ptr::read_volatile((UART + offset) as *const u8) }
}
fn wr(offset: usize, value: u8) {
    unsafe { core::ptr::write_volatile((UART + offset) as *mut u8, value) };
}
fn put(byte: u8) {
    while rd(5) & 0x20 == 0 {
        core::hint::spin_loop();
    }
    wr(0, byte);
}
fn text(bytes: &[u8]) {
    for &byte in bytes {
        put(byte);
    }
}
fn must(rc: isize, what: &str) {
    if rc != 0 {
        log("uart_rx_driver: failed ");
        log(what);
        log(" rc=");
        log_dec(rc as usize);
        log("\n");
        exit(2);
    }
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    // 16550: RX interrupt only, FIFO enabled. Output is polled, so THRE cannot
    // steal the same PLIC source while the driver is processing input.
    wr(1, 0);
    wr(2, 1);
    wr(4, 0x08);
    wr(1, 1);
    text(b"aista: uart-rx-ready\n");
    let mut received = [0u8; PAYLOAD_LEN];
    let mut count = 0usize;
    let mut wakeups = 0usize;
    while count < PAYLOAD_LEN {
        let mut word = 0u64;
        let ptr = &mut word as *mut u64 as usize;
        unsafe {
            must(syscall(SYS_NOTIFY_WAIT, NOTIFY, ptr, u64::MAX as usize, 0), "wait");
        }
        if word & UART_IRQ_BIT == 0 {
            exit(3);
        }
        wakeups += 1;
        // The kernel decoupled and completed the PLIC claim before waking us.
        // Drain only bytes actually present, then acknowledge to re-arm input.
        while rd(5) & 0x01 != 0 {
            let byte = rd(0);
            if count >= PAYLOAD_LEN {
                exit(4);
            }
            received[count] = byte;
            count += 1;
            put(byte);
            if count == PAYLOAD_LEN {
                wr(1, 0);
                break;
            }
        }
        unsafe {
            must(syscall(SYS_NOTIFY_ACK, NOTIFY, 0, 0, 0), "ack");
        }
    }
    if received != *b"uart-rx:ping\n" || wakeups == 0 {
        exit(5);
    }
    // Device is quiescent (IER=0) before the final loop acknowledge and exit.
    text(b"aista: uart-rx-ok\n");
    exit(0)
}
