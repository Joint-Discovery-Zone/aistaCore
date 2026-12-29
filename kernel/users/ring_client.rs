//! Zero-copy multi-frame shared ring buffer producer client.
//!
//! Allocates 5 pages from its granted Untyped memory pool, maps them into its
//! own address space, shares derived capabilities with `ring_service`, streams
//! 32 KiB (8 × 4 KiB blocks) across the 4-page ring with lock-free atomics and
//! notification doorbells, and verifies the service's checksum with zero kernel
//! payload copies.
#![no_std]
#![no_main]

#[path = "aista_sdk.rs"]
mod sdk;

use aista_abi::*;
use core::panic::PanicInfo;
use sdk::mem::{AddressSpace, Frame};
use sdk::ring::{RingControl, DOORBELL_DATA, DOORBELL_SPACE, RING_SLOTS, SLOT_BYTES};
use sdk::untyped::Untyped;
use sdk::{exit, log, yield_now, Cap, Client, Error, Message, Sender};

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("ring_client: panic\n");
    exit(99)
}

const CTRL_VA: usize = 0x7200_0000;
const DATA_VA: usize = 0x7201_0000;
const FINISH_MAGIC: u64 = 0x5249_4e47_444f_4e45;
const TOTAL_BLOCKS: u64 = 8;

fn send_pair(sender: &Sender, c0: Cap, c1: Cap, tag: u64) {
    let msg = Message::new([tag, 0, 0, 0]);
    let mut pair = (c0, c1);
    loop {
        match Cap::send_caps2(pair.0, pair.1, sender, &msg) {
            Ok(()) => return,
            Err((Error::TryAgain, a, b)) => {
                pair = (a, b);
                let _ = yield_now();
            }
            Err(_) => exit(21),
        }
    }
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    // Slot 0: service endpoint send; Slot 1: own AS cap; Slot 2: Untyped cap (6+ pages).
    let sender = Sender::from_cap(Cap::from_raw(0));
    let space = AddressSpace::from_cap(Cap::from_raw(1));
    let ut = Untyped::from_cap(Cap::from_raw(2));

    let doorbell = match ut.retype_notification() {
        Ok(n) => n,
        Err(_) => exit(22),
    };
    let ctrl_frame = match ut.retype_frame() {
        Ok(f) => f,
        Err(_) => exit(23),
    };
    let d0 = match ut.retype_frame() {
        Ok(f) => f,
        Err(_) => exit(24),
    };
    let d1 = match ut.retype_frame() {
        Ok(f) => f,
        Err(_) => exit(24),
    };
    let d2 = match ut.retype_frame() {
        Ok(f) => f,
        Err(_) => exit(24),
    };
    let d3 = match ut.retype_frame() {
        Ok(f) => f,
        Err(_) => exit(24),
    };
    let data_frames: [Frame; RING_SLOTS] = [d0, d1, d2, d3];

    if ctrl_frame
        .map(&space, CTRL_VA, PROT_READ | PROT_WRITE)
        .is_err()
    {
        exit(25);
    }
    for i in 0..RING_SLOTS {
        if data_frames[i]
            .map(&space, DATA_VA + i * SLOT_BYTES, PROT_READ | PROT_WRITE)
            .is_err()
        {
            exit(26);
        }
    }

    unsafe { RingControl::init(CTRL_VA as *mut RingControl) };

    // Share derived RW capabilities to the consumer service (2 caps per transfer).
    let c_share = match ctrl_frame.derive(PROT_READ | PROT_WRITE) {
        Ok(f) => f.into_cap(),
        Err(_) => exit(27),
    };
    let bell_share = match doorbell.derive(RIGHT_NOTIFY | RIGHT_WAIT) {
        Ok(c) => c,
        Err(_) => exit(27),
    };
    send_pair(&sender, c_share, bell_share, 1);

    let s0 = match data_frames[0].derive(PROT_READ | PROT_WRITE) {
        Ok(f) => f.into_cap(),
        Err(_) => exit(28),
    };
    let s1 = match data_frames[1].derive(PROT_READ | PROT_WRITE) {
        Ok(f) => f.into_cap(),
        Err(_) => exit(28),
    };
    send_pair(&sender, s0, s1, 2);

    let s2 = match data_frames[2].derive(PROT_READ | PROT_WRITE) {
        Ok(f) => f.into_cap(),
        Err(_) => exit(28),
    };
    let s3 = match data_frames[3].derive(PROT_READ | PROT_WRITE) {
        Ok(f) => f.into_cap(),
        Err(_) => exit(28),
    };
    send_pair(&sender, s2, s3, 3);

    // Stream 8 × 4 KiB blocks (32 KiB total, wrapping the 4-page ring twice).
    let ctrl = unsafe { &*(CTRL_VA as *const RingControl) };
    let mut sent = 0u64;
    let mut total_sum = 0u64;
    while sent < TOTAL_BLOCKS {
        if let Some((seq, slot_idx)) = ctrl.try_produce_slot() {
            let base = DATA_VA + slot_idx * SLOT_BYTES;
            let mut sum = 0u32;
            let seed = (seq as u8).wrapping_mul(37).wrapping_add(11);
            for off in 0..SLOT_BYTES {
                let b = seed.wrapping_add((off as u8).wrapping_mul(5));
                unsafe { core::ptr::write_volatile((base + off) as *mut u8, b) };
                sum = sum.wrapping_add(b as u32);
            }
            total_sum = total_sum.wrapping_add(sum as u64);
            ctrl.commit_produce(seq, SLOT_BYTES as u32, sum);
            let _ = doorbell.signal(DOORBELL_DATA);
            sent += 1;
        } else {
            let _ = doorbell.wait_mask(DOORBELL_SPACE);
        }
    }

    let client = Client::new(sender);
    let reply = match client.call(&Message::new([FINISH_MAGIC, TOTAL_BLOCKS, total_sum, 0])) {
        Ok(m) => m,
        Err(_) => exit(29),
    };
    if reply.words[0] != FINISH_MAGIC
        || reply.words[1] != TOTAL_BLOCKS
        || reply.words[2] != total_sum
    {
        exit(30);
    }

    for i in 0..RING_SLOTS {
        let _ = data_frames[i].unmap(&space, DATA_VA + i * SLOT_BYTES);
    }
    let _ = ctrl_frame.unmap(&space, CTRL_VA);
    for f in data_frames {
        f.close();
    }
    ctrl_frame.close();
    doorbell.close();
    client.close();
    space.close();
    ut.close();
    log("aista: ring-zero-copy-32k-ok\n");
    exit(0)
}
