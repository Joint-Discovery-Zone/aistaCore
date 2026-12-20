//! Hart-affinity probe. Handle 0 is a notification capability used to report
//! which single physical hart the task observed. The loop is long enough to
//! span several timer preemptions, so re-selection after being parked Ready is
//! exercised as well. Exits 0 only if every observation named one hart.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! { exit(99) }

const PROBE_LOOPS: usize = 60_000;

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    let handle = syscall(SYS_CAP_RESOLVE, 0, 0, 0, 0);
    if handle < 0 { exit(1); }
    let first = syscall(SYS_HARTID, 0, 0, 0, 0);
    if first < 0 || first >= 4 { exit(2); }
    for _ in 0..PROBE_LOOPS {
        if syscall(SYS_HARTID, 0, 0, 0, 0) != first { exit(3); }
    }
    if syscall(
        SYS_NOTIFY_SIGNAL,
        handle as usize,
        1usize << (first as usize),
        0,
        0,
    ) != 0
    {
        exit(4);
    }
    exit(0)
}
