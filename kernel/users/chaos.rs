//! Opt-in deterministic pseudo-random syscall storm. This task owns no
//! capabilities; it only exercises read-only calls, yield, and expected
//! failures on invalid/unknown handles. It must make progress, never block,
//! never panic, and observe a nondecreasing virtual clock.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! { exit(99) }

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    *state
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    let mut state = (arg as u64) ^ 0xa5a5_5a5a_c3c3_3c3c;
    let mut last_time = 0isize;
    let mut i = 0usize;
    while i < 4096 {
        let x = next(&mut state);
        let a = (x >> 8) as usize;
        let b = (x >> 24) as usize;
        match x & 7 {
            0 => { if syscall(SYS_YIELD, a, b, 0, 0) != 0 { exit(11); } }
            1 => { if syscall(SYS_HARTID, a, b, 0, 0) as usize >= 4 { exit(12); } }
            2 => {
                let now: isize = syscall(SYS_RDTIME, a, b, 0, 0);
                if now < last_time { exit(13); }
                last_time = now;
            }
            3 => {
                // Undefined syscall numbers must fail closed, never alias a
                // valid number or mutate state, regardless of argument noise.
                let number = 100 + (a % 500);
                if syscall(number, a, b, a ^ b, 0) != ERR_NOSYS { exit(14); }
            }
            4 => {
                let handle = 1 + (a % 4096);
                if syscall(SYS_NOTIFY_SIGNAL, handle, a, b, 0) >= 0 { exit(15); }
            }
            5 => {
                let handle = 1 + (a % 4096);
                if syscall(SYS_NOTIFY_WAIT_MASK, handle, b, a, 0) >= 0 { exit(16); }
            }
            6 => {
                let handle = 1 + (a % 4096);
                if syscall(SYS_MAP, handle, handle ^ b, a, RIGHT_READ) >= 0 { exit(17); }
            }
            _ => {
                let handle = 1 + (a % 4096);
                if syscall(SYS_CAP_DELETE, handle, a, b, 0) >= 0 { exit(18); }
            }
        }
        i += 1;
    }
    exit(0)
}
