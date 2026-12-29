//! User-mode Memory Service built on `KIND_UNTYPED`.
//!
//! Holds NO bootstrap authority: slot 0 is the RPC server endpoint, slot 1 is
//! an Untyped memory capability granted by init, and slot 2 is a send-only
//! delivery channel to the client. Enforces a per-client page quota and
//! retypes Frames and Endpoints on demand without kernel allocation policy.
#![no_std]
#![no_main]

#[path = "aista_sdk.rs"]
mod sdk;

use core::panic::PanicInfo;
use sdk::untyped::Untyped;
use sdk::{exit, log, Cap, Message, Receiver, Sender, Server};

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("mem_service: panic\n");
    exit(99)
}

const MAGIC: u64 = 0x4d45_4d53_5643_0001;
const OP_ALLOC_FRAME: u64 = 1;
const OP_ALLOC_ENDPOINT: u64 = 2;
const OP_SHUTDOWN: u64 = 3;
const ST_OK: u64 = 0;
const ST_QUOTA: u64 = 1;
const ST_ERR: u64 = 2;

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(quota_pages: usize) -> ! {
    let server = Server::new(Receiver::from_cap(Cap::from_raw(0)), 10);
    let pool = Untyped::from_cap(Cap::from_raw(1));
    let delivery = Sender::from_cap(Cap::from_raw(2));
    let mut issued_frames = 0usize;
    let mut issued_eps = 0usize;

    loop {
        let (req, reply) = match server.receive() {
            Ok(pair) => pair,
            Err(_) => exit(10),
        };
        if req.words[0] != MAGIC {
            let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
            continue;
        }
        match req.words[1] {
            OP_ALLOC_FRAME => {
                if issued_frames >= quota_pages {
                    let _ = reply.send(&Message::new([MAGIC, ST_QUOTA, issued_frames as u64, 0]));
                    continue;
                }
                match pool.retype_frame() {
                    Ok(frame) => {
                        let env = Message::new([MAGIC, OP_ALLOC_FRAME, issued_frames as u64, 0]);
                        match frame.send_to(&delivery, &env, 0) {
                            Ok(()) => {
                                issued_frames += 1;
                                let _ = reply.send(&Message::new([
                                    MAGIC,
                                    ST_OK,
                                    issued_frames as u64,
                                    (quota_pages - issued_frames) as u64,
                                ]));
                            }
                            Err((_, f)) => {
                                f.close();
                                let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
                            }
                        }
                    }
                    Err(_) => {
                        let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
                    }
                }
            }
            OP_ALLOC_ENDPOINT => match pool.retype_endpoint() {
                Ok(ep) => {
                    let env = Message::new([MAGIC, OP_ALLOC_ENDPOINT, issued_eps as u64, 0]);
                    match ep.send_to(&delivery, &env, 0) {
                        Ok(()) => {
                            issued_eps += 1;
                            let _ = reply.send(&Message::new([MAGIC, ST_OK, issued_eps as u64, 0]));
                        }
                        Err((_, c)) => {
                            c.close();
                            let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
                        }
                    }
                }
                Err(_) => {
                    let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
                }
            },
            OP_SHUTDOWN => {
                let _ = reply.send(&Message::new([
                    MAGIC,
                    ST_OK,
                    issued_frames as u64,
                    issued_eps as u64,
                ]));
                pool.close();
                delivery.close();
                log("aista: mem-service-done\n");
                exit(0)
            }
            _ => {
                let _ = reply.send(&Message::new([MAGIC, ST_ERR, 0, 0]));
            }
        }
    }
}
