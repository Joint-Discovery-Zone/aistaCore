//! Genuine multi-segment RISC-V ELF64 user program loaded by U-mode `elf_loader`.
//!
//! Exercises all four classic ELF sections under strict W^X enforcement:
//! - `.text`   (R|X)
//! - `.rodata` (R)
//! - `.data`   (R|W, non-zero file-initialized mutable static)
//! - `.bss`    (R|W, 4 KiB zero-initialized memory NOT present in file bytes)
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use common::{exit, log};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("elf_demo: panic\n");
    exit(99)
}

static RODATA_TABLE: [u64; 4] = [
    0x1111_2222_3333_4444,
    0x5555_6666_7777_8888,
    0x9999_aaaa_bbbb_cccc,
    0xdddd_eeee_ffff_0001,
];

static mut DATA_COUNTER: u64 = 0x1234_5678_9abc_def0;

// 4 KiB pure .bss buffer: not stored in the ELF file (`p_memsz > p_filesz`).
static mut BSS_BUFFER: [u64; 512] = [0u64; 512];

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    // 1. Verify .rodata integrity.
    if RODATA_TABLE[0] != 0x1111_2222_3333_4444 || RODATA_TABLE[3] != 0xdddd_eeee_ffff_0001 {
        exit(10);
    }
    // 2. Verify .data initial value and writability.
    unsafe {
        let cur = core::ptr::read_volatile(core::ptr::addr_of!(DATA_COUNTER));
        if cur != 0x1234_5678_9abc_def0 {
            exit(11);
        }
        let next = cur.wrapping_add(arg as u64);
        core::ptr::write_volatile(core::ptr::addr_of_mut!(DATA_COUNTER), next);
        if core::ptr::read_volatile(core::ptr::addr_of!(DATA_COUNTER)) != next {
            exit(12);
        }
        // 3. Verify entire 4 KiB .bss segment was zero-initialized by U-mode ELF loader.
        let bss_ptr = core::ptr::addr_of_mut!(BSS_BUFFER) as *mut u64;
        for i in 0..512usize {
            if core::ptr::read_volatile(bss_ptr.add(i)) != 0 {
                exit(13);
            }
            core::ptr::write_volatile(bss_ptr.add(i), (i as u64).wrapping_mul(0x9e37));
        }
        for i in 0..512usize {
            if core::ptr::read_volatile(bss_ptr.add(i)) != (i as u64).wrapping_mul(0x9e37) {
                exit(14);
            }
        }
    }
    log("aista: user-elf64-loaded-ok\n");
    exit(0)
}
