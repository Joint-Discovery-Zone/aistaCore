//! Ordinary SDK client: allocate and map a frame, share a derived capability
//! with a separate service, verify its in-place writes, then return the frame.
#![no_std]
#![no_main]

#[path = "aista_sdk.rs"]
mod sdk;
use aista_abi::*;
use sdk::{exit, log, mem::{AddressSpace, Frame}, Cap, Client, Message, Sender};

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
    // Init grants only ALLOC_FRAME in slot 2 and our own AS in slot 3.
    let authority = Cap::from_raw(2);
    let space = AddressSpace::from_cap(Cap::from_raw(3));
    let frame = match Frame::allocate(&authority) { Ok(f) => f, Err(_) => exit(20) };
    if frame.map(&space, SHARED_VA, PROT_READ | PROT_WRITE).is_err() { exit(21); }
    let mut sum = 0u64;
    for i in 0..BYTES {
        let b = pattern(i);
        unsafe { core::ptr::write_volatile((SHARED_VA + i) as *mut u8, b); }
        sum = sum.wrapping_add(b as u64);
    }
    let remote = match frame.derive(PROT_READ | PROT_WRITE) { Ok(f) => f, Err(_) => exit(22) };
    let sender = Sender::from_cap(Cap::from_raw(0));
    let attach = Message::new([ATTACH_MAGIC, BYTES as u64, sum, 0]);
    // send_to consumes the derived handle only on success. A failure returns
    // it to this caller for retry or explicit close.
    if remote.send_to(&sender, &attach, 1).is_err() { exit(23); }
    let client = Client::new(sender);
    let request = Message::new([CHECK_MAGIC, BYTES as u64, sum, 0]);
    let answer = match client.call(&request) { Ok(m) => m, Err(_) => exit(24) };
    if answer.words[0] != sum || answer.words[1] != ACK_MAGIC || answer.words[2] != CHECK_MAGIC || answer.words[3] != BYTES as u64 { exit(25); }
    // These stores were performed by the service in another address space and
    // are checked through this client's pre-existing mapping, not a reply copy.
    let ack = unsafe { core::ptr::read_volatile((SHARED_VA + 64) as *const u64) };
    let proof = unsafe { core::ptr::read_volatile((SHARED_VA + 72) as *const u64) };
    if ack != ACK_MAGIC || proof != (sum ^ CHECK_MAGIC) { exit(26); }
    if frame.unmap(&space, SHARED_VA).is_err() { exit(27); }
    // The service has unmapped and dropped its derived capability. With no
    // alias and no live PTE, the original handle can return this frame to the
    // kernel's reusable bank rather than leaking it on client exit.
    if frame.donate().is_err() { exit(28); }
    client.close();
    space.close();
    log("aista: blob-sdk-zero-copy-ok\n");
    exit(0)
}
