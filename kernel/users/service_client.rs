//! Ordinary unprivileged client that discovers the persistent U-mode UART
//! driver service dynamically via `registry_service` and writes text through
//! it over typed SDK RPC (holding zero MMIO, IRQ, or bootstrap capabilities).
#![no_std]
#![no_main]

#[path = "aista_sdk.rs"]
mod sdk;

use core::panic::PanicInfo;
use sdk::{exit, log, yield_now, Cap, Client, Error, Message, Receiver, Sender};

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("service_client: panic\n");
    exit(99)
}

const REG_MAGIC: u64 = 0x5245_4753_5643_0001;
const REG_OP_LOOKUP: u64 = 2;
const SVC_UART_ID: u64 = 0x5541_5254;
const UART_MAGIC: u64 = 0x5541_5254_5356_4331;
const UART_OP_WRITE: u8 = 1;
const UART_OP_SHUTDOWN: u8 = 2;

fn uart_write(client: &Client, text: &[u8]) -> bool {
    let mut off = 0usize;
    while off < text.len() {
        let n = (text.len() - off).min(24);
        let mut buf = [0u8; 24];
        buf[..n].copy_from_slice(&text[off..off + n]);
        let w1 = u64::from_le_bytes([buf[0], buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], buf[7]]);
        let w2 = u64::from_le_bytes([buf[8], buf[9], buf[10], buf[11], buf[12], buf[13], buf[14], buf[15]]);
        let w3 = u64::from_le_bytes([buf[16], buf[17], buf[18], buf[19], buf[20], buf[21], buf[22], buf[23]]);
        let hdr = (UART_MAGIC & !0xffff) | ((n as u64) << 8) | (UART_OP_WRITE as u64);
        let rep = match client.call(&Message::new([hdr, w1, w2, w3])) {
            Ok(m) => m,
            Err(_) => return false,
        };
        if rep.words[0] != UART_MAGIC || rep.words[1] != 0 || rep.words[2] != n as u64 {
            return false;
        }
        off += n;
    }
    true
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    // Slot 0: Registry RPC send cap; Slot 1: delivery inbox recv cap.
    let reg = Client::new(Sender::from_cap(Cap::from_raw(0)));
    let inbox = Receiver::from_cap(Cap::from_raw(1));

    // Negative lookup for unknown service returns ST_NOT_FOUND (1).
    let missing = match reg.call(&Message::new([REG_MAGIC, REG_OP_LOOKUP, 0xdead, 0])) {
        Ok(m) => m,
        Err(_) => exit(10),
    };
    if missing.words[0] != REG_MAGIC || missing.words[1] != 1 {
        exit(11);
    }

    // Discover persistent UART driver service dynamically by name ID.
    let found = match reg.call(&Message::new([REG_MAGIC, REG_OP_LOOKUP, SVC_UART_ID, 0])) {
        Ok(m) => m,
        Err(_) => exit(12),
    };
    if found.words[0] != REG_MAGIC || found.words[1] != 0 {
        exit(13);
    }
    let mut env = Message::new([0; 4]);
    let uart_cap = loop {
        match inbox.receive_cap(&mut env, 10) {
            Ok(c) => break c,
            Err(Error::TryAgain) => {
                let _ = yield_now();
            }
            Err(_) => exit(14),
        }
    };
    let uart = Client::new(Sender::from_cap(uart_cap));
    if !uart_write(&uart, b"aista: uart-service-rpc-ok\n") {
        exit(15);
    }
    let bye_hdr = (UART_MAGIC & !0xffff) | (UART_OP_SHUTDOWN as u64);
    let rep = match uart.call(&Message::new([bye_hdr, 0, 0, 0])) {
        Ok(m) => m,
        Err(_) => exit(16),
    };
    if rep.words[1] != 0 {
        exit(17);
    }
    uart.close();
    reg.close();
    exit(0)
}
