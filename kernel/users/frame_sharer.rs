//! Two tasks in independent address spaces share one physical frame. Mode 0
//! publishes MAGIC1 and waits for MAGIC2; mode 1 waits for MAGIC1, writes
//! MAGIC2, and reports observation. Both map their own AS/frame capabilities
//! from explicit slots received from init.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("frame_sharer: panic\n");
    exit(99)
}

const VA_SHARED: usize = 0x5000_0000;
const MAGIC1: u64 = 0x1357_9bdf_2468_ace0;
const MAGIC2: u64 = 0xfeed_face_cafe_beef;

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(mode: usize) -> ! {
    log("frame_sharer: mode="); log_dec(mode);
    log(" hart="); log_dec(syscall(SYS_HARTID, 0, 0, 0, 0) as usize); log("\n");
    if syscall(SYS_MAP, 1, 2, VA_SHARED, PROT_READ | PROT_WRITE) != 0 {
        exit(2);
    }
    let p = VA_SHARED as *mut u64;
    if mode == 0 {
        if syscall(SYS_NOTIFY_SIGNAL, 3, 1, 0, 0) != 0 { exit(3); }
        unsafe { core::ptr::write_volatile(p, MAGIC1) };
        while unsafe { core::ptr::read_volatile(p) } != MAGIC2 {
            core::hint::spin_loop();
        }
        if syscall(SYS_NOTIFY_SIGNAL, 3, 2, 0, 0) != 0 { exit(4); }
        loop { let _ = unsafe { core::ptr::read_volatile(p) }; }
    } else {
        if syscall(SYS_NOTIFY_SIGNAL, 3, 1, 0, 0) != 0 { exit(5); }
        while unsafe { core::ptr::read_volatile(p) } != MAGIC1 {
            core::hint::spin_loop();
        }
        unsafe { core::ptr::write_volatile(p, MAGIC2) };
        if syscall(SYS_NOTIFY_SIGNAL, 3, 2, 0, 0) != 0 { exit(6); }
        exit(0)
    }
}
