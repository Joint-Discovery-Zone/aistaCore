//! Independent fixed-state audit service. Handle 0 receives typed calls.
//! It knows nothing about the KV store's private table or kernel interfaces.
#![no_std]
#![no_main]

#[path = "aista_sdk.rs"]
mod sdk;

use core::panic::PanicInfo;
use sdk::audit::AuditLog;
use sdk::{exit, log, Cap, Receiver, Server};

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("audit_service: panic\n");
    exit(99)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    let server = Server::new(Receiver::from_cap(Cap::from_raw(0)), 12);
    log("aista: audit-service-ready\n");
    let mut log = AuditLog::new();
    loop {
        let (request, reply) = match server.receive() {
            Ok(pair) => pair,
            Err(_) => exit(2),
        };
        let (response, stop) = log.handle(&request);
        if reply.send(&response).is_err() {
            exit(3);
        }
        if stop {
            exit(0);
        }
    }
}
