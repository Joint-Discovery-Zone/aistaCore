//! RISC-V Sv39 MMU constants, PTE accessors, address-space switching, barriers,
//! and monotonic timebase read.

use core::arch::asm;
use core::ptr::{read_volatile, write_volatile};

pub const PAGE_SIZE: usize = 4096;
pub const RAM_BASE: usize = 0x8000_0000;

pub const PTE_V: u64 = 1 << 0;
pub const PTE_R: u64 = 1 << 1;
pub const PTE_W: u64 = 1 << 2;
pub const PTE_X: u64 = 1 << 3;
pub const PTE_U: u64 = 1 << 4;
pub const PTE_A: u64 = 1 << 6;
pub const PTE_D: u64 = 1 << 7;
/// Software bit marking a leaf that maps device memory, not an arena frame.
pub const PTE_IO: u64 = 1 << 8;

/// Sv39 level-2 leaf: identity-map 1 GiB of RAM to S-mode only.
pub const RAM_IDENTITY_PTE: u64 = (((RAM_BASE >> 12) as u64) << 10) | 0xcf;
/// Sv39 level-2 leaf: S-only identity window for low MMIO (PLIC, UART).
/// U-mode cannot access this window because the U bit is clear.
pub const LOW_MMIO_IDENTITY_PTE: u64 = 0xc7;
pub const PLIC_IDENTITY_PTE: u64 = (((0x0c00_0000usize >> 12) as u64) << 10) | 0xc7;
pub const PLIC_CONTEXT_PTE: u64 = (((0x0c20_0000usize >> 12) as u64) << 10) | 0xc7;

pub const PTE_RXU: u64 = PTE_V | PTE_R | PTE_X | PTE_U | PTE_A | PTE_D;
pub const PTE_RWU: u64 = PTE_V | PTE_R | PTE_W | PTE_U | PTE_A | PTE_D;

#[inline]
pub fn read_pte(table: usize, index: usize) -> u64 {
    unsafe { read_volatile((table + index * 8) as *const u64) }
}

#[inline]
pub fn write_pte(table: usize, index: usize, value: u64) {
    unsafe { write_volatile((table + index * 8) as *mut u64, value) };
}

#[inline]
pub fn pte_pa(pte: u64) -> usize {
    ((pte >> 10) << 12) as usize
}

#[inline]
pub fn is_leaf(pte: u64) -> bool {
    pte & (PTE_R | PTE_W | PTE_X) != 0
}

#[inline]
pub fn fence_rw() {
    unsafe { asm!("fence rw, rw", options(nostack)) };
}

#[inline]
pub fn fence_i() {
    unsafe { asm!("fence.i", options(nostack)) };
}

#[inline]
pub fn flush_local_tlb() {
    unsafe { asm!("sfence.vma", options(nostack)) };
}

/// Read the physical root address currently installed in `satp`.
#[inline]
pub fn current_satp_root() -> usize {
    let satp: usize;
    unsafe { asm!("csrr {}, satp", out(reg) satp, options(nostack, nomem)) };
    (satp & ((1usize << 44) - 1)) << 12
}

/// Install a page-table root and invalidate non-global translations.
/// # Safety
/// `root` must be a live page table whose identity map covers this kernel.
#[inline]
pub unsafe fn switch_address_space(root: usize) {
    let satp = (8usize << 60) | (root >> 12);
    asm!("csrw satp, {}", "sfence.vma", in(reg) satp);
}

#[inline]
pub fn read_time() -> u64 {
    let t: u64;
    unsafe { asm!("rdtime {}", out(reg) t, options(nostack, nomem)) };
    t
}
