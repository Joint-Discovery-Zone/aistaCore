//! Fixed-capacity key/value resource service. Handle 0 receives calls.
//! arg 1 is the deterministic crash fixture: acknowledge receipt via
//! notification handle 1, then wait to be killed without sending a reply.
#![no_std]
#![no_main]

#[path = "aista_sdk.rs"]
mod sdk;

use core::panic::PanicInfo;
use sdk::kv::KvStore;
use sdk::{exit, log, Cap, Notification, Receiver, Server};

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
    let mut store = KvStore::new();
    loop {
        let (request, reply) = match server.receive() {
            Ok(pair) => pair,
            Err(_) => exit(2),
        };
        let (response, stop) = store.handle(&request);
        if reply.send(&response).is_err() {
            exit(3);
        }
        if stop {
            exit(0);
        }
    }
}
