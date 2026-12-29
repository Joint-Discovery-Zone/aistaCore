//! RISC-V Platform-Level Interrupt Controller (PLIC) HAL for QEMU `virt`.
//!
//! Only raw register mechanics (priority, enable, threshold, claim/complete)
//! live here. Notification binding and capability checks stay in `objects`.

use crate::arch::trap::MAX_HARTS;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::Ordering;

pub const PLIC_BASE: usize = 0x0c00_0000;
const PLIC_PRIORITY: usize = PLIC_BASE;
const PLIC_ENABLE_BASE: usize = PLIC_BASE + 0x2000;
const PLIC_CONTEXT_BASE: usize = PLIC_BASE + 0x20_0000;
pub const PLIC_MAX_SOURCES: usize = 1023;

#[inline]
fn plic_read(addr: usize) -> u32 {
    unsafe { read_volatile(addr as *const u32) }
}

#[inline]
fn plic_write(addr: usize, value: u32) {
    unsafe { write_volatile(addr as *mut u32, value) };
}

pub unsafe fn plic_set_priority(irq: usize, priority: u32) {
    if irq == 0 || irq > PLIC_MAX_SOURCES {
        return;
    }
    plic_write(PLIC_PRIORITY + irq * 4, priority);
}

/// Enable or disable one PLIC source on the S-mode context of every online
/// hart so delegated interrupts remain delivery-safe across task migration.
pub unsafe fn plic_set_enable_all(irq: usize, enable: bool) {
    if irq == 0 || irq > PLIC_MAX_SOURCES {
        return;
    }
    let mask = crate::ONLINE_MASK.load(Ordering::Acquire);
    for h in 0..MAX_HARTS {
        if mask & (1usize << h) == 0 {
            continue;
        }
        let ctx = 2 * h + 1;
        let addr = PLIC_ENABLE_BASE + ctx * 0x80 + (irq / 32) * 4;
        let mut bits = plic_read(addr);
        let bit = 1u32 << (irq % 32);
        if enable {
            bits |= bit;
        } else {
            bits &= !bit;
        }
        plic_write(addr, bits);
        if enable {
            // OpenSBI may leave S-mode context threshold non-zero (e.g. 7).
            // Arm the S context to threshold 0 whenever a delegated source is enabled.
            plic_write(PLIC_CONTEXT_BASE + ctx * 0x1000, 0);
        }
    }
}

/// Claim a pending external interrupt for `hart`'s S-mode context. Returns 0
/// if no interrupt is pending.
pub unsafe fn plic_claim(hart: usize) -> usize {
    let ctx = 2 * hart + 1;
    let claim_addr = PLIC_CONTEXT_BASE + ctx * 0x1000 + 4;
    plic_read(claim_addr) as usize
}

/// Complete a previously claimed interrupt on `hart`'s S-mode context.
/// Note: PLIC claim and complete share offset 4 within each context page.
pub unsafe fn plic_complete(hart: usize, irq: usize) {
    let ctx = 2 * hart + 1;
    let claim_addr = PLIC_CONTEXT_BASE + ctx * 0x1000 + 4;
    plic_write(claim_addr, irq as u32);
}
