//! Capability transfer test service. Handle 0 is a receive-only endpoint.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("cap_receiver: panic\n");
    exit(99)
}

fn receive(ep: usize, msg: &mut [u64; 4], slots: &[u16]) -> isize {
    syscall(
        SYS_RECV_CAPS,
        ep,
        msg.as_mut_ptr() as usize,
        slots.as_ptr() as usize,
        slots.len(),
    )
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    log("cap_receiver: hart=");
    log_dec(syscall(SYS_HARTID, 0, 0, 0, 0) as usize);
    log("\n");
    let mut msg = [0u64; 4];
    if arg == 0 {
        let rc = receive(0, &mut msg, &[3]);
        if rc != 1 || msg[0] != 0x4341_5053_4d53_4731 {
            exit(2);
        }
        if syscall(SYS_NOTIFY_SIGNAL, 3, 1, 0, 0) != 0 {
            exit(3);
        }
        let mut word = 0u64;
        if syscall(SYS_NOTIFY_WAIT, 3, &mut word as *mut u64 as usize, 1, 0) != 0
            || word != 1
        {
            exit(4);
        }
        exit(0);
    }

    // Two-capability message, all-or-nothing destination failures. Nothing
    // below may dequeue the message until the last, valid [1, 2] attempt.
    if receive(0, &mut msg, &[0, 1]) != ERR_BUSY {
        exit(10);
    }
    let mut plain = [0u64; 4];
    if syscall(SYS_RECV, 0, plain.as_mut_ptr() as usize, 0, 0) != ERR_INVAL {
        exit(11);
    }
    if receive(0, &mut msg, &[1, 1]) != ERR_INVAL {
        exit(12);
    }
    if receive(0, &mut msg, &[1]) != ERR_INVAL {
        exit(13);
    }
    if receive(0, &mut msg, &[1, 64]) != ERR_INVAL {
        exit(14);
    }
    // Wrong pointer must fail before touching the queue.
    if syscall(SYS_RECV_CAPS, 0, 0, msg.as_mut_ptr() as usize, 2) != ERR_FAULT {
        exit(15);
    }
    if receive(0, &mut msg, &[5, 2]) != 2 || msg[3] != 0xfeed_face_cafe_beef {
        exit(16);
    }
    if syscall(SYS_NOTIFY_SIGNAL, 5, 1, 0, 0) != 0
        || syscall(SYS_NOTIFY_SIGNAL, 2, 2, 0, 0) != 0
    {
        exit(17);
    }
    let mut word = 0u64;
    if syscall(SYS_NOTIFY_WAIT, 5, &mut word as *mut u64 as usize, 3, 0) != 0 || word != 1 {
        exit(18);
    }
    word = 0;
    if syscall(SYS_NOTIFY_WAIT, 2, &mut word as *mut u64 as usize, 3, 0) != 0 || word != 2 {
        exit(19);
    }
    exit(0)
}
