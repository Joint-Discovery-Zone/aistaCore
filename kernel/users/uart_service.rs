//! Persistent U-mode 16550 UART Driver Service.
//!
//! Slot 0: RPC server endpoint (`RIGHT_RECV`)
//! Slot 1: PLIC IRQ 10 notification capability (`RIGHT_WAIT`)
//! Virtual address `0x3000_0000`: mapped 16550 UART MMIO page
//!
//! Serves arbitrary unprivileged clients over typed SDK RPC (`OP_WRITE`, up to
//! 22 inline bytes per request) by driving real 16550 hardware via MMIO + PLIC
//! THRE interrupts until receiving `OP_SHUTDOWN`.
#![no_std]
#![no_main]

#[path = "aista_sdk.rs"]
mod sdk;

use aista_abi::*;
use core::panic::PanicInfo;
use core::ptr::{read_volatile, write_volatile};
use sdk::{exit, log, Cap, Message, Receiver, Server};

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("uart_service: panic\n");
    exit(99)
}

const UART_VA: usize = 0x3000_0000;
const IRQ_SLOT: usize = 1;
const UART_IRQ_BIT: u64 = 1 << 10;
const MAGIC: u64 = 0x5541_5254_5356_4331;
const OP_WRITE: u8 = 1;
const OP_SHUTDOWN: u8 = 2;
const ST_OK: u64 = 0;
const ST_ERR: u64 = 1;

fn raw_sys(n: usize, a0: usize, a1: usize, a2: usize, a3: usize) -> isize {
    let ret: isize;
    unsafe {
        core::arch::asm!(
            "ecall",
            inlateout("a0") a0 => ret,
            in("a1") a1,
            in("a2") a2,
            in("a3") a3,
            in("a7") n,
            options(nostack)
        );
    }
    ret
}

fn transmit_irq_driven(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    let mut word = 0u64;
    unsafe {
        while read_volatile((UART_VA + 5) as *const u8) & 0x20 == 0 {
            core::hint::spin_loop();
        }
        write_volatile(UART_VA as *mut u8, bytes[0]);
        if bytes.len() == 1 {
            return true;
        }
        // Enable THRE interrupt for remaining bytes.
        write_volatile((UART_VA + 1) as *mut u8, 0x02);
    }
    let mut idx = 1usize;
    while idx < bytes.len() {
        let rc = raw_sys(
            SYS_NOTIFY_WAIT,
            IRQ_SLOT,
            &mut word as *mut u64 as usize,
            u64::MAX as usize,
            0,
        );
        if rc != 0 || (word & UART_IRQ_BIT) == 0 {
            unsafe { write_volatile((UART_VA + 1) as *mut u8, 0) };
            return false;
        }
        unsafe {
            while read_volatile((UART_VA + 5) as *const u8) & 0x20 == 0 {
                core::hint::spin_loop();
            }
            write_volatile(UART_VA as *mut u8, bytes[idx]);
        }
        idx += 1;
        if idx == bytes.len() {
            unsafe { write_volatile((UART_VA + 1) as *mut u8, 0) };
        }
        if raw_sys(SYS_NOTIFY_ACK, IRQ_SLOT, 0, 0, 0) != 0 {
            return false;
        }
    }
    true
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    let server = Server::new(Receiver::from_cap(Cap::from_raw(0)), 12);
    let mut total_bytes = 0u64;
    loop {
        let (req, reply) = match server.receive() {
            Ok(p) => p,
            Err(_) => exit(10),
        };
        let magic_and_hdr = req.words[0];
        let op = (magic_and_hdr & 0xff) as u8;
        let len = ((magic_and_hdr >> 8) & 0xff) as usize;
        if (magic_and_hdr >> 16) != (MAGIC >> 16) {
            let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
            continue;
        }
        match op {
            OP_WRITE => {
                if len > 24 {
                    let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
                    continue;
                }
                let mut buf = [0u8; 24];
                buf[0..8].copy_from_slice(&req.words[1].to_le_bytes());
                buf[8..16].copy_from_slice(&req.words[2].to_le_bytes());
                buf[16..24].copy_from_slice(&req.words[3].to_le_bytes());
                if !transmit_irq_driven(&buf[..len]) {
                    let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
                    exit(11);
                }
                total_bytes += len as u64;
                let _ = reply.send(&Message::new([MAGIC, ST_OK, len as u64, total_bytes]));
            }
            OP_SHUTDOWN => {
                let _ = reply.send(&Message::new([MAGIC, ST_OK, total_bytes, 0]));
                exit(0)
            }
            _ => {
                let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
            }
        }
    }
}
