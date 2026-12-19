//! Ordinary high-level client for the key/value service.
//! arg 0: exercise normal service lifecycle through typed SDK methods.
//! arg 1: observe in-flight failure, replace the stale handle using the
//! capability delivered on control endpoint handle 1, then continue on the
//! replacement service instance.
#![no_std]
#![no_main]

#[path = "aista_sdk.rs"]
mod sdk;

use core::panic::PanicInfo;
use sdk::audit::AuditClient;
use sdk::kv::{KvClient, CAPACITY};
use sdk::{exit, log, log_dec, Cap, Error, Message, Receiver, Sender};

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("kv_client: panic\n");
    exit(99)
}

fn exercise(store: &KvClient, full: bool) -> bool {
    if store.ping() != Ok(CAPACITY) {
        return false;
    }
    match store.get(0x1111) {
        Ok(None) => {}
        _ => return false,
    }
    if store.put(0x1111, 0xaaaa_bbbb_cccc_dddd).is_err() { return false; }
    if store.get(0x1111) != Ok(Some(0xaaaa_bbbb_cccc_dddd)) { return false; }
    if store.put(0x1111, 0x1234).is_err() { return false; }
    if store.get(0x1111) != Ok(Some(0x1234)) { return false; }
    if full {
        for k in 1..CAPACITY as u64 {
            if store.put(k + 100, k * 17).is_err() { return false; }
        }
        if store.put(999, 1) != Err(Error::Busy) { return false; }
        if store.get(999).is_err() { return false; }
        if store.get(101) != Ok(Some(17)) { return false; }
        // Updating an existing entry remains possible at capacity.
        if store.put(101, 99).is_err() || store.get(101) != Ok(Some(99)) { return false; }
    }
    if store.delete(0x1111) != Ok(true) { return false; }
    if store.get(0x1111) != Ok(None) { return false; }
    if store.delete(0x1111) != Ok(false) { return false; }
    true
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    let mut store = KvClient::new(Sender::from_cap(Cap::from_raw(0)));
    let audit = AuditClient::new(Sender::from_cap(Cap::from_raw(3)));
    if arg == 0 {
        if !exercise(&store, true) {
            log("kv_client: normal request sequence failed\n");
            exit(4);
        }
        if store.shutdown().is_err() {
            exit(5);
        }
        store.close();
        let audited = audit.count();
        if audited.map_or(true, |count| count == 0) {
            exit(14);
        }
        if audit.shutdown().is_err() {
            exit(15);
        }
        audit.close();
        log("aista: kv-sdk-client-ok\n");
        exit(0)
    }
    // The server has removed this call from the endpoint and signalled init
    // before being killed. Its Reply capability must fail this call.
    let in_flight = store.get(7);
    log("kv_client: in-flight result=");
    match in_flight {
        Ok(_) => log("unexpected-success\n"),
        Err(Error::NoEntry) => log("no-entry\n"),
        Err(Error::Unknown(code)) => {
            log("kernel-error-");
            log_dec(code.wrapping_abs() as usize);
            log("\n");
        }
        Err(_) => log("other-error\n"),
    }
    if in_flight != Err(Error::NoEntry) {
        exit(6);
    }
    // Discard only the old server handle. This also drops the final reference
    // to the dead service's endpoint object if the parent released its copy.
    store.close();

    let control = Receiver::from_cap(Cap::from_raw(1));
    let mut envelope = Message::new([0; 4]);
    let new_endpoint = loop {
        match control.receive_cap(&mut envelope, 2) {
            Ok(cap) => break cap,
            Err(Error::TryAgain) => {
                if sdk::yield_now().is_err() { exit(7); }
            }
            Err(_) => exit(8),
        }
    };
    if envelope.words[0] != 0x4b56_5245_434f_5632
        || envelope.words[1] != 1
    {
        exit(9);
    }
    let replacement = KvClient::new(Sender::from_cap(new_endpoint));
    if replacement.ping() != Ok(CAPACITY) {
        exit(10);
    }
    // State belongs to an instance, not to the old endpoint: the replacement
    // starts empty, and the old endpoint handle cannot address it.
    if replacement.get(7) != Ok(None) {
        exit(11);
    }
    if !exercise(&replacement, false) {
        exit(12);
    }
    if replacement.shutdown().is_err() {
        exit(13);
    }
    replacement.close();
    let audited = audit.count();
    if audited.map_or(true, |count| count == 0) {
        exit(14);
    }
    if audit.shutdown().is_err() {
        exit(15);
    }
    audit.close();
    log("aista: kv-sdk-client-recovered\n");
    exit(0)
}
