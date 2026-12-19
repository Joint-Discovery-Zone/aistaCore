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
    let mut i = 0usize;
    while i < arg {
        let h: isize = syscall(SYS_ENDPOINT, 0, 0, 0, 0);
        if h < 0 { exit(21); }
        if syscall(SYS_NOTIFY_SIGNAL, h as usize, 0, 0, 0) != ERR_BADF { exit(22); }
        if syscall(SYS_CAP_DELETE, h as usize, 0, 0, 0) != 0 { exit(23); }
        if syscall(SYS_NOTIFY_SIGNAL, h as usize, 0, 0, 0) != ERR_BADF { exit(24); }
        if syscall(SYS_CAP_DELETE, h as usize, 0, 0, 0) != ERR_BADF { exit(25); }
        i += 1;
    }
    exit(0)
}
