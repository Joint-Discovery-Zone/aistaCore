//! User-mode Service Registry & Discovery Service.
//!
//! Slot 0: RPC server endpoint (`RIGHT_RECV`)
//! Slot 1: Capability registration inbox (`RIGHT_RECV`)
//! Slot 2: Capability delivery outbox (`RIGHT_SEND`)
//!
//! Services register `(service_id, endpoint_send_cap)`. Clients look up
//! `service_id` and receive a freshly derived `RIGHT_SEND` leaf capability via
//! `SYS_CAP_SEND_TAGGED`. Re-registering an existing `service_id` replaces the
//! old handle cleanly (supporting supervised service restarts).
#![no_std]
#![no_main]

#[path = "aista_sdk.rs"]
mod sdk;

use aista_abi::*;
use core::panic::PanicInfo;
use sdk::{exit, log, yield_now, Cap, Error, Message, Receiver, Sender, Server};

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("registry_service: panic\n");
    exit(99)
}

const MAGIC: u64 = 0x5245_4753_5643_0001;
const OP_REGISTER: u64 = 1;
const OP_LOOKUP: u64 = 2;
const OP_SHUTDOWN: u64 = 3;
const ST_OK: u64 = 0;
const ST_NOT_FOUND: u64 = 1;
const ST_FULL: u64 = 2;
const ST_ERR: u64 = 3;
const MAX_SERVICES: usize = 8;

struct Entry {
    id: u64,
    cap: Option<Cap>,
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    let server = Server::new(Receiver::from_cap(Cap::from_raw(0)), 10);
    let inbox = Receiver::from_cap(Cap::from_raw(1));
    let outbox = Sender::from_cap(Cap::from_raw(2));

    let mut table: [Entry; MAX_SERVICES] = [
        Entry { id: 0, cap: None },
        Entry { id: 0, cap: None },
        Entry { id: 0, cap: None },
        Entry { id: 0, cap: None },
        Entry { id: 0, cap: None },
        Entry { id: 0, cap: None },
        Entry { id: 0, cap: None },
        Entry { id: 0, cap: None },
    ];

    loop {
        let (req, reply) = match server.receive() {
            Ok(p) => p,
            Err(_) => exit(10),
        };
        if req.words[0] != MAGIC {
            let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
            continue;
        }
        match req.words[1] {
            OP_REGISTER => {
                let svc_id = req.words[2];
                if svc_id == 0 {
                    let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
                    continue;
                }
                // Find existing slot to replace or first free slot.
                let mut target = None;
                for i in 0..MAX_SERVICES {
                    if table[i].cap.is_some() && table[i].id == svc_id {
                        target = Some(i);
                        break;
                    }
                }
                if target.is_none() {
                    for i in 0..MAX_SERVICES {
                        if table[i].cap.is_none() {
                            target = Some(i);
                            break;
                        }
                    }
                }
                let Some(idx) = target else {
                    let _ = reply.send(&Message::new([MAGIC, ST_FULL, 0, 0]));
                    continue;
                };
                // Drop old cap first so destination cap slot `20 + idx` is free.
                if let Some(old) = table[idx].cap.take() {
                    old.close();
                }
                let mut env = Message::new([0; 4]);
                let received = loop {
                    match inbox.receive_cap(&mut env, 20 + idx) {
                        Ok(c) => break Ok(c),
                        Err(Error::TryAgain) => {
                            let _ = yield_now();
                        }
                        Err(e) => break Err(e),
                    }
                };
                match received {
                    Ok(c) => {
                        table[idx].id = svc_id;
                        table[idx].cap = Some(c);
                        let _ = reply.send(&Message::new([MAGIC, ST_OK, svc_id, 0]));
                    }
                    Err(_) => {
                        let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
                    }
                }
            }
            OP_LOOKUP => {
                let svc_id = req.words[2];
                let mut found = None;
                for i in 0..MAX_SERVICES {
                    if table[i].cap.is_some() && table[i].id == svc_id {
                        found = Some(i);
                        break;
                    }
                }
                let Some(idx) = found else {
                    let _ = reply.send(&Message::new([MAGIC, ST_NOT_FOUND, svc_id, 0]));
                    continue;
                };
                let derived = match table[idx].cap.as_ref().unwrap().derive(RIGHT_SEND) {
                    Ok(c) => c,
                    Err(_) => {
                        let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
                        continue;
                    }
                };
                let env = Message::new([MAGIC, OP_LOOKUP, svc_id, 0]);
                match derived.send_to(&outbox, &env, 0) {
                    Ok(()) => {
                        let _ = reply.send(&Message::new([MAGIC, ST_OK, svc_id, 0]));
                    }
                    Err((_, c)) => {
                        c.close();
                        let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
                    }
                }
            }
            OP_SHUTDOWN => {
                for i in 0..MAX_SERVICES {
                    if let Some(c) = table[i].cap.take() {
                        c.close();
                    }
                }
                let _ = reply.send(&Message::new([MAGIC, ST_OK, 0, 0]));
                outbox.close();
                log("aista: registry-service-done\n");
                exit(0)
            }
            _ => {
                let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
            }
        }
    }
}
