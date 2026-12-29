//! Zero-copy multi-frame shared ring buffer consumer service.
//!
//! Receives 1 control frame + 4 data frames (16 KiB ring) + 1 doorbell
//! notification over its endpoint, maps all 5 pages into its own independent
//! Sv39 address space, verifies 8 streamed 4 KiB blocks (32 KiB total) without
//! kernel data copies, and returns the aggregate checksum over RPC.
#![no_std]
#![no_main]

#[path = "aista_sdk.rs"]
mod sdk;

use aista_abi::*;
use core::panic::PanicInfo;
use sdk::mem::{AddressSpace, Frame};
use sdk::ring::{RingControl, DOORBELL_DATA, DOORBELL_SPACE, RING_MAGIC, RING_SLOTS, SLOT_BYTES};
use sdk::{exit, log, yield_now, Cap, Error, Message, Notification, Receiver, Server};

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("ring_service: panic\n");
    exit(99)
}

const CTRL_VA: usize = 0x7100_0000;
const DATA_VA: usize = 0x7101_0000;
const FINISH_MAGIC: u64 = 0x5249_4e47_444f_4e45;
const TOTAL_BLOCKS: u64 = 8;

fn recv_pair(rx: &Receiver, s0: usize, s1: usize) -> (Cap, Cap) {
    let mut msg = Message::new([0; 4]);
    loop {
        match rx.receive_caps2(&mut msg, s0, s1) {
            Ok(pair) => return pair,
            Err(Error::TryAgain) => {
                let _ = yield_now();
            }
            Err(_) => exit(11),
        }
    }
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    // Slot 0: endpoint recv; Slot 1: own AddressSpace cap.
    let rx = Receiver::from_cap(Cap::from_raw(0));
    let space = AddressSpace::from_cap(Cap::from_raw(1));

    // Receive (ctrl_frame, doorbell), then (data0, data1), then (data2, data3).
    let (ctrl_cap, bell_cap) = recv_pair(&rx, 10, 11);
    let (d0_cap, d1_cap) = recv_pair(&rx, 12, 13);
    let (d2_cap, d3_cap) = recv_pair(&rx, 14, 15);

    let ctrl_frame = Frame::from_cap(ctrl_cap);
    let doorbell = Notification::from_cap(bell_cap);
    let data_frames = [
        Frame::from_cap(d0_cap),
        Frame::from_cap(d1_cap),
        Frame::from_cap(d2_cap),
        Frame::from_cap(d3_cap),
    ];

    if ctrl_frame
        .map(&space, CTRL_VA, PROT_READ | PROT_WRITE)
        .is_err()
    {
        exit(12);
    }
    for i in 0..RING_SLOTS {
        if data_frames[i]
            .map(&space, DATA_VA + i * SLOT_BYTES, PROT_READ | PROT_WRITE)
            .is_err()
        {
            exit(13);
        }
    }

    let ctrl = unsafe { &*(CTRL_VA as *const RingControl) };
    if unsafe { core::ptr::read_volatile(&ctrl.magic) } != RING_MAGIC {
        exit(14);
    }

    let mut received = 0u64;
    let mut agg_sum = 0u64;
    while received < TOTAL_BLOCKS {
        if let Some((seq, slot_idx, len, expected_sum)) = ctrl.try_consume_slot() {
            if seq != received || len as usize != SLOT_BYTES {
                exit(15);
            }
            let base = DATA_VA + slot_idx * SLOT_BYTES;
            let mut sum = 0u32;
            for off in 0..SLOT_BYTES {
                let b = unsafe { core::ptr::read_volatile((base + off) as *const u8) };
                sum = sum.wrapping_add(b as u32);
            }
            if sum != expected_sum {
                exit(16);
            }
            agg_sum = agg_sum.wrapping_add(sum as u64);
            ctrl.commit_consume(seq);
            let _ = doorbell.signal(DOORBELL_SPACE);
            received += 1;
        } else {
            let _ = doorbell.wait_mask(DOORBELL_DATA);
        }
    }

    // Unmap and release all shared frame handles before replying.
    for i in 0..RING_SLOTS {
        let _ = data_frames[i].unmap(&space, DATA_VA + i * SLOT_BYTES);
    }
    let _ = ctrl_frame.unmap(&space, CTRL_VA);
    for f in data_frames {
        f.close();
    }
    ctrl_frame.close();
    doorbell.close();

    // Serve final verification RPC.
    let server = Server::new(rx, 20);
    let (req, reply) = match server.receive() {
        Ok(p) => p,
        Err(_) => exit(17),
    };
    if req.words[0] != FINISH_MAGIC || req.words[1] != TOTAL_BLOCKS {
        exit(18);
    }
    if reply
        .send(&Message::new([FINISH_MAGIC, received, agg_sum, 0]))
        .is_err()
    {
        exit(19);
    }
    space.close();
    exit(0)
}
