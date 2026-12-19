//! Fixed-capacity key/value resource service. Handle 0 receives calls.
//! arg 1 is the deterministic crash fixture: acknowledge receipt via
//! notification handle 1, then wait to be killed without sending a reply.
#![no_std]
#![no_main]

#[path = "aista_sdk.rs"]
mod sdk;

use core::panic::PanicInfo;
use sdk::audit::AuditClient;
use sdk::kv::KvStore;
use sdk::{exit, log, Cap, Notification, Receiver, Sender, Server};

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("kv_service: panic\n");
    exit(99)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    let server = Server::new(Receiver::from_cap(Cap::from_raw(0)), 12);
    if arg == 1 {
        let ready = Notification::from_cap(Cap::from_raw(1));
        let (_request, _reply) = match server.receive() {
            Ok(pair) => pair,
            Err(_) => exit(10),
        };
        if ready.signal(1).is_err() {
            exit(11);
        }
        let _ = ready.wait(2);
        exit(12)
    }
    log("aista: kv-service-ready\n");
    // Handle 2 is a send-only capability to an independent audit service.
    // Audit happens before the local store mutates, so a dead audit peer does
    // not leave a successful mutation with an unacknowledged request.
    let audit = AuditClient::new(Sender::from_cap(Cap::from_raw(2)));
    let mut store = KvStore::new();
    loop {
        let (request, reply) = match server.receive() {
            Ok(pair) => pair,
            Err(_) => exit(2),
        };
        if audit.record((request.words[1] & 0xff) as u8, request.words[2]).is_err() {
            exit(4);
        }
        let (response, stop) = store.handle(&request);
        if reply.send(&response).is_err() {
            exit(3);
        }
        if stop {
            exit(0);
        }
    }
}
