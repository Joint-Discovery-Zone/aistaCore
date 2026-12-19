//! Opt-in legal capability lifecycle churn: create/delete endpoint caps in
//! owned slots, verify invalid-handle rejection after deletion and successful
//! slot reuse, using only the derived authority granted by init. It also
//! transfers a later-generation capability through the tagged ABI and rejects
//! the stale tag and the legacy u16 slot form.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! { exit(99) }

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    let mut previous = isize::MAX;
    let mut i = 0usize;
    while i < arg {
        let h: isize = syscall(SYS_ENDPOINT, 0, 0, 0, 0);
        if h < 0 || h == previous { exit(21); }
        let slot = (h as usize) & 0xff;
        if syscall(SYS_NOTIFY_SIGNAL, h as usize, 0, 0, 0) != ERR_BADF { exit(22); }
        if syscall(SYS_CAP_DELETE, h as usize, 0, 0, 0) != 0 { exit(23); }
        // Both the tagged snapshot and the legacy numeric slot must fail once
        // the slot is empty or has been assigned a new generation.
        if syscall(SYS_NOTIFY_SIGNAL, h as usize, 0, 0, 0) != ERR_BADF { exit(24); }
        let fresh: isize = syscall(SYS_ENDPOINT, 0, 0, 0, 0);
        if fresh < 0 || fresh == h { exit(25); }
        if syscall(SYS_NOTIFY_SIGNAL, h as usize, 0, 0, 0) != ERR_BADF { exit(26); }
        if syscall(SYS_CAP_DELETE, h as usize, 0, 0, 0) != ERR_BADF { exit(27); }
        if syscall(SYS_NOTIFY_SIGNAL, slot, 0, 0, 0) != ERR_BADF { exit(28); }
        if syscall(SYS_CAP_RESOLVE, slot, 0, 0, 0) != fresh { exit(29); }
        if syscall(SYS_NOTIFY_SIGNAL, fresh as usize, 0, 0, 0) != ERR_BADF { exit(30); }
        if syscall(SYS_CAP_DELETE, fresh as usize, 0, 0, 0) != 0 { exit(31); }
        if syscall(SYS_CAP_DELETE, fresh as usize, 0, 0, 0) != ERR_BADF { exit(32); }
        previous = fresh;
        i += 1;
    }
    // Transfer a capability whose slot generation is now far beyond one.
    // Channel endpoint stays in slot 1; payload and receive destination reuse
    // slot 2 and therefore have nontrivial tags.
    let channel = syscall(SYS_ENDPOINT, 0, 0, 0, 0);
    if channel < 0 { exit(33); }
    let old_payload = syscall(SYS_ENDPOINT, 0, 0, 0, 0);
    if old_payload < 0 || syscall(SYS_CAP_DELETE, old_payload as usize, 0, 0, 0) != 0 { exit(34); }
    let payload = syscall(SYS_ENDPOINT, 0, 0, 0, 0);
    if payload < 0 || payload == old_payload { exit(35); }
    let slot = (payload as usize) & 0xff;
    if slot != 2 { exit(36); }
    let message = [0u64; 4];
    let legacy = [slot as u16];
    if syscall(SYS_CAP_SEND, channel as usize, message.as_ptr() as usize, legacy.as_ptr() as usize, 1) != ERR_BADF {
        exit(37);
    }
    if syscall(SYS_CAP_RESOLVE, slot, 0, 0, 0) != payload { exit(38); }
    let old_handles = [old_payload as u64];
    if syscall(SYS_CAP_SEND_TAGGED, channel as usize, message.as_ptr() as usize, old_handles.as_ptr() as usize, 1) != ERR_BADF {
        exit(39);
    }
    if syscall(SYS_CAP_RESOLVE, slot, 0, 0, 0) != payload { exit(40); }
    let handles = [payload as u64];
    if syscall(SYS_CAP_SEND_TAGGED, channel as usize, message.as_ptr() as usize, handles.as_ptr() as usize, 1) != 0 {
        exit(41);
    }
    if syscall(SYS_CAP_RESOLVE, slot, 0, 0, 0) != ERR_BADF { exit(42); }
    let mut received = [0u64; 4];
    let destination = [slot as u16];
    if syscall(SYS_RECV_CAPS, channel as usize, received.as_mut_ptr() as usize, destination.as_ptr() as usize, 1) != 1 {
        exit(43);
    }
    let installed = syscall(SYS_CAP_RESOLVE, slot, 0, 0, 0);
    if installed < 0 || installed == payload { exit(44); }
    if syscall(SYS_CAP_DELETE, payload as usize, 0, 0, 0) != ERR_BADF { exit(45); }
    if syscall(SYS_CAP_DELETE, installed as usize, 0, 0, 0) != 0 { exit(46); }
    if syscall(SYS_CAP_DELETE, channel as usize, 0, 0, 0) != 0 { exit(47); }
    exit(0)
}
