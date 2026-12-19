//! U-mode direct zero-copy frame mapping and sharing smoke.
//! handle 1 = own address space, handle 2 = frame with read/write rights.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("shared_frame: panic\n");
    exit(99)
}

const VA_A: usize = 0x5000_0000;
const VA_B: usize = 0x5000_1000;
const MAGIC: u64 = 0x5a5a_00ff_1234_abcd;

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    log("shared_frame: hart=");
    log_dec(syscall(SYS_HARTID, 0, 0, 0, 0) as usize);
    log("\n");
    let rw = PROT_READ | PROT_WRITE;
    // Two distinct virtual aliases of the same physical frame in one AS.
    if syscall(SYS_MAP, 1, 2, VA_A, rw) != 0 || syscall(SYS_MAP, 1, 2, VA_B, rw) != 0 {
        exit(2);
    }
    unsafe {
        core::ptr::write_volatile(VA_A as *mut u64, MAGIC);
        if core::ptr::read_volatile(VA_B as *const u64) != MAGIC {
            exit(3);
        }
    }
    // Hardware-enforced downgrade of one alias; the other alias keeps access.
    if syscall(SYS_PROTECT, 1, VA_B, PROT_READ, 0) != 0 {
        exit(4);
    }
    if unsafe { core::ptr::read_volatile(VA_B as *const u64) } != MAGIC {
        exit(5);
    }
    unsafe {
        // W^X / write permission was removed from VA_B, not from VA_A.
        core::ptr::write_volatile(VA_A as *mut u64, MAGIC ^ 0xffff);
    }
    if unsafe { core::ptr::read_volatile(VA_B as *const u64) } != (MAGIC ^ 0xffff) {
        exit(6);
    }
    if syscall(SYS_UNMAP, 1, VA_A, 0, 0) != 0
        || syscall(SYS_UNMAP, 1, VA_A, 0, 0) != ERR_NOENT
    {
        exit(7);
    }
    if syscall(SYS_PROTECT, 1, VA_A, PROT_READ | PROT_WRITE, 0) != ERR_NOENT {
        exit(11);
    }
    if syscall(SYS_MAP, 1, 2, VA_A, rw) != 0 {
        exit(8);
    }
    // Unmapping the first alias did not free the frame: second alias pinned it.
    if unsafe { core::ptr::read_volatile(VA_A as *const u64) } != (MAGIC ^ 0xffff) {
        exit(9);
    }
    if syscall(SYS_UNMAP, 1, VA_A, 0, 0) != 0 || syscall(SYS_UNMAP, 1, VA_B, 0, 0) != 0 {
        exit(10);
    }
    exit(0)
}
