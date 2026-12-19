//! Opt-in legal capability lifecycle churn: create/delete endpoint caps in
//! owned slots, verify invalid-handle rejection after deletion and successful
//! slot reuse, using only the derived authority granted by init. NOTE: handles
//! are slot indices; an old numeric handle will name a newly installed cap
//! after reuse. This test therefore does NOT claim generation-tagged handles.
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
    exit(0)
}
