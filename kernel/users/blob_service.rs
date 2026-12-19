//! Zero-copy blob verifier: receives a derived Frame capability, maps it into
//! its own address space and validates the producer's bytes in place.
#![no_std]
#![no_main]

#[path = "aista_sdk.rs"]
mod sdk;
use aista_abi::*;
use sdk::{exit, log, mem::{AddressSpace, Frame}, Cap, Error, Message, Receiver, Server, yield_now};

use core::panic::PanicInfo;
#[panic_handler]
fn panic(_info: &PanicInfo) -> ! { log("blob: panic\n"); exit(99) }

const SHARED_VA: usize = 0x7000_0000;
const ATTACH_MAGIC: u64 = 0x424c_4f42_4154_4348;
const CHECK_MAGIC: u64 = 0x424c_4f42_4348_4543;
const ACK_MAGIC: u64 = 0x424c_4f42_4143_4b31;
const BYTES: usize = 64;

fn pattern(i: usize) -> u8 { (0x5a_u8).wrapping_add((i as u8).wrapping_mul(3)) }

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    log("aista: blob-service-ready\n");
    let receive = Receiver::from_cap(Cap::from_raw(0));
    let mut attach = Message::new([0; 4]);
    let remote = loop {
        match receive.receive_cap(&mut attach, 1) {
            Ok(cap) => break cap,
            Err(Error::TryAgain) => { let _ = yield_now(); }
            Err(_) => exit(10),
        }
    };
    if attach.words[0] != ATTACH_MAGIC || attach.words[1] != BYTES as u64 { exit(11); }
    let space = AddressSpace::from_cap(Cap::from_raw(2));
    let frame = Frame::from_cap(remote);
    if frame.map(&space, SHARED_VA, PROT_READ | PROT_WRITE).is_err() { exit(12); }
    let mut sum = 0u64;
    for i in 0..BYTES {
        let byte = unsafe { core::ptr::read_volatile((SHARED_VA + i) as *const u8) };
        if byte != pattern(i) { exit(13); }
        sum = sum.wrapping_add(byte as u64);
    }
    // Publish the service's own marker through the producer's mapping without
    // a kernel copy or shared-memory window. The producer observes it later.
    unsafe {
        core::ptr::write_volatile((SHARED_VA + 64) as *mut u64, ACK_MAGIC);
        core::ptr::write_volatile((SHARED_VA + 72) as *mut u64, sum ^ CHECK_MAGIC);
    }
    if frame.unmap(&space, SHARED_VA).is_err() { exit(14); }
    // Drop the temporary derived frame and AS grants before serving the RPC;
    // the producer's mapping and root frame capability remain independent.
    frame.close();
    let server = Server::new(receive, 3);
    let (request, reply) = match server.receive() {
        Ok(pair) => pair,
        Err(_) => exit(15),
    };
    if request.words[0] != CHECK_MAGIC || request.words[1] != BYTES as u64 || request.words[2] != sum { exit(16); }
    let answer = Message::new([sum, ACK_MAGIC, CHECK_MAGIC, BYTES as u64]);
    let _ = reply.send(&answer);
    log("aista: blob-service-done\n");
    exit(0)
}
