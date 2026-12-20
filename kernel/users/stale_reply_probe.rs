//! Stale Reply-slot probe. Handle 0 is a receive endpoint, handle 1 a
//! notification capability used as a progress gate.
//!   1. Park in SYS_RECV_REPLY with a reserved slot; a plain SYS_SEND wakes
//!      the task with a normal message (the reservation must not survive).
//!   2. Signal bit 2, then park in plain SYS_RECV.
//!   3. A concurrent SYS_CALL must not mistake this plain receiver for a
//!      RECV_REPLY waiter: plain SYS_RECV returns 0 only when init delivers a
//!      plain message afterwards. Any non-zero return means the stale slot
//!      caused a Reply capability to be installed into a plain receive.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! { exit(99) }

const FIRST_MSG: u64 = 0x1111_2222_3333_4444;

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    let note = syscall(SYS_CAP_RESOLVE, 1, 0, 0, 0);
    if note < 0 { exit(1); }
    if syscall(SYS_NOTIFY_SIGNAL, note as usize, 1, 0, 0) != 0 { exit(2); }
    let mut first = [0u64; 4];
    let rc = syscall(SYS_RECV_REPLY, 0, first.as_mut_ptr() as usize, 5, 0);
    if rc != 0 || first[0] != FIRST_MSG {
        log("stale_probe: first message rc=");
        log_dec(rc as usize);
        log("\n");
        exit(3);
    }
    if syscall(SYS_NOTIFY_SIGNAL, note as usize, 2, 0, 0) != 0 { exit(4); }
    let mut second = [0u64; 4];
    let rc = syscall(SYS_RECV, 0, second.as_mut_ptr() as usize, 0, 0);
    if rc != 0 {
        log("stale_probe: plain receive hijacked rc=");
        log_dec(rc as usize);
        log("\n");
        exit(5);
    }
    if second[0] != 0xaaaa_bbbb_cccc_dddd {
        exit(6);
    }
    if syscall(SYS_NOTIFY_SIGNAL, note as usize, 4, 0, 0) != 0 { exit(7); }
    exit(0)
}
