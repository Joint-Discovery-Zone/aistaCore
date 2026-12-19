//! Physical frame allocator, Sv39 address spaces and explicit user copies.
//!
//! All memory is identity-addressable in S-mode. Frame pages are reference
//! counted; page-table pages are raw pages owned by exactly one address space.
#![allow(static_mut_refs)]

use aista_abi::*;
use core::arch::asm;
use core::ptr::{addr_of, read_volatile, write_volatile};

pub const PAGE_SIZE: usize = 4096;
pub const ARENA_PAGES: usize = 512;
const RAM_BASE: usize = 0x8000_0000;

pub const PTE_V: u64 = 1 << 0;
pub const PTE_R: u64 = 1 << 1;
pub const PTE_W: u64 = 1 << 2;
pub const PTE_X: u64 = 1 << 3;
pub const PTE_U: u64 = 1 << 4;
const PTE_A: u64 = 1 << 6;
const PTE_D: u64 = 1 << 7;
/// Sv39 level-2 leaf: identity-map 1 GiB of RAM to S-mode only.
pub const RAM_IDENTITY_PTE: u64 = (((RAM_BASE >> 12) as u64) << 10) | 0xcf;
/// Sv39 level-2 leaf: S-only identity window for low MMIO (PLIC, UART).
/// U-mode cannot access this window because the U bit is clear.
pub const LOW_MMIO_IDENTITY_PTE: u64 = 0xc7;
pub const PTE_RXU: u64 = PTE_V | PTE_R | PTE_X | PTE_U | PTE_A | PTE_D;
pub const PTE_RWU: u64 = PTE_V | PTE_R | PTE_W | PTE_U | PTE_A | PTE_D;

#[repr(C, align(4096))]
struct Arena([u8; ARENA_PAGES * PAGE_SIZE]);
static mut ARENA: Arena = Arena([0; ARENA_PAGES * PAGE_SIZE]);

pub static mut PAGE_USED: [bool; ARENA_PAGES] = [false; ARENA_PAGES];
pub static mut PAGE_IS_FRAME: [bool; ARENA_PAGES] = [false; ARENA_PAGES];
pub static mut PAGE_REFS: [u32; ARENA_PAGES] = [0; ARENA_PAGES];
pub static mut PAGE_EXEC_MAPS: [u32; ARENA_PAGES] = [0; ARENA_PAGES];
pub static mut PAGE_GEN: [u16; ARENA_PAGES] = [0; ARENA_PAGES];
/// Upper bound on references to one frame; far above the maximum number of
/// leaf mappings the 512-page page-table arena can create.
pub const MAX_FRAME_REFS: u32 = 1 << 20;

/// Kernel-only idle page table. It is never freed and has no user mappings.
#[repr(C, align(4096))]
struct RootPage([u64; 512]);
const KERNEL_ROOT_INIT: RootPage = {
    let mut p = [0u64; 512];
    p[0] = LOW_MMIO_IDENTITY_PTE;
    p[2] = RAM_IDENTITY_PTE;
    RootPage(p)
};
static mut KERNEL_ROOT: RootPage = KERNEL_ROOT_INIT;

pub fn kernel_root() -> usize {
    addr_of!(KERNEL_ROOT) as usize
}

pub fn page_addr(ppn: usize) -> usize {
    addr_of!(ARENA) as usize + ppn * PAGE_SIZE
}

/// Convert an identity-mapped physical address back to an arena index.
pub fn page_index(addr: usize) -> usize {
    let base = addr_of!(ARENA) as usize;
    addr.wrapping_sub(base) / PAGE_SIZE
}

fn next_generation(g: u16) -> u16 {
    let n = g.wrapping_add(1);
    if n == 0 { 1 } else { n }
}

fn zero_page(ppn: usize) {
    unsafe { core::ptr::write_bytes(page_addr(ppn) as *mut u8, 0, PAGE_SIZE) };
}

/// Allocate a kernel-owned raw page (page table, bootstrap image/stack).
/// Raw pages are never exposed as Frame capabilities and are freed explicitly.
pub fn alloc_raw_page() -> Option<usize> {
    unsafe {
        for i in 0..ARENA_PAGES {
            if !PAGE_USED[i] {
                PAGE_USED[i] = true;
                PAGE_IS_FRAME[i] = false;
                PAGE_REFS[i] = 0;
                PAGE_EXEC_MAPS[i] = 0;
                PAGE_GEN[i] = next_generation(PAGE_GEN[i]);
                zero_page(i);
                return Some(i);
            }
        }
    }
    None
}

/// Free a raw page by physical page number.
pub fn raw_free(ppn: usize) {
    unsafe {
        if ppn >= ARENA_PAGES || !PAGE_USED[ppn] || PAGE_IS_FRAME[ppn] {
            panic!("raw_free: bad page");
        }
        PAGE_USED[ppn] = false;
        PAGE_REFS[ppn] = 0;
        PAGE_EXEC_MAPS[ppn] = 0;
    }
}

/// Allocate a Frame page with its first reference owned by the new cap.
pub fn alloc_frame_page() -> Option<usize> {
    unsafe {
        for i in 0..ARENA_PAGES {
            if !PAGE_USED[i] {
                PAGE_USED[i] = true;
                PAGE_IS_FRAME[i] = true;
                PAGE_REFS[i] = 1;
                PAGE_EXEC_MAPS[i] = 0;
                PAGE_GEN[i] = next_generation(PAGE_GEN[i]);
                zero_page(i);
                return Some(i);
            }
        }
    }
    None
}

pub fn frame_ref_inc(ppn: usize) -> bool {
    unsafe {
        if ppn >= ARENA_PAGES || !PAGE_USED[ppn] || !PAGE_IS_FRAME[ppn] {
            return false;
        }
        if PAGE_REFS[ppn] >= MAX_FRAME_REFS {
            return false;
        }
        PAGE_REFS[ppn] += 1;
        true
    }
}

/// Drop one Frame reference. The page returns to the allocator at zero.
pub fn frame_ref_dec(ppn: usize) {
    unsafe {
        if ppn >= ARENA_PAGES || !PAGE_USED[ppn] || !PAGE_IS_FRAME[ppn] {
            panic!("frame_ref_dec: bad frame");
        }
        PAGE_REFS[ppn] -= 1;
        if PAGE_REFS[ppn] == 0 {
            PAGE_USED[ppn] = false;
            PAGE_IS_FRAME[ppn] = false;
            PAGE_EXEC_MAPS[ppn] = 0;
        }
    }
}

/// Track executable mappings of a frame so it cannot be written while mapped
/// executable (enforces W^X at the mapping/write boundary).
pub fn frame_exec_map_inc(ppn: usize) {
    unsafe {
        if ppn < ARENA_PAGES && PAGE_USED[ppn] && PAGE_IS_FRAME[ppn] {
            PAGE_EXEC_MAPS[ppn] = PAGE_EXEC_MAPS[ppn].saturating_add(1);
        }
    }
}

pub fn frame_exec_map_dec(ppn: usize) {
    unsafe {
        if ppn < ARENA_PAGES && PAGE_EXEC_MAPS[ppn] > 0 {
            PAGE_EXEC_MAPS[ppn] -= 1;
        }
    }
}

pub fn frame_exec_mapped(ppn: usize) -> bool {
    unsafe { ppn < ARENA_PAGES && PAGE_EXEC_MAPS[ppn] > 0 }
}

pub fn read_pte(table: usize, index: usize) -> u64 {
    unsafe { read_volatile((table + index * 8) as *const u64) }
}

pub fn write_pte(table: usize, index: usize, value: u64) {
    unsafe { write_volatile((table + index * 8) as *mut u64, value) };
}

fn pte_pa(pte: u64) -> usize {
    ((pte >> 10) << 12) as usize
}

fn is_leaf(pte: u64) -> bool {
    pte & (PTE_R | PTE_W | PTE_X) != 0
}

/// Create an empty user page table with only the S-mode identity leaf.
pub fn create_user_root() -> Option<usize> {
    let ppn = alloc_raw_page()?;
    let root = page_addr(ppn);
    write_pte(root, 0, LOW_MMIO_IDENTITY_PTE);
    write_pte(root, 2, RAM_IDENTITY_PTE);
    Some(root)
}

/// Translate a user protection bit set into leaf PTE flags.
/// W^X is enforced in software: a mapping cannot be writable and executable
/// at the same time.
pub fn user_pte_flags(prot: usize) -> Option<u64> {
    let allowed = PROT_READ | PROT_WRITE | PROT_EXEC;
    if prot == 0 || prot & !allowed != 0 {
        return None;
    }
    if prot & PROT_WRITE != 0 && prot & PROT_READ == 0 {
        return None; // RISC-V reserved encoding: W=1,R=0
    }
    if prot & PROT_WRITE != 0 && prot & PROT_EXEC != 0 {
        return None; // W^X
    }
    let mut f = PTE_V | PTE_U | PTE_A | PTE_D;
    if prot & PROT_READ != 0 {
        f |= PTE_R;
    }
    if prot & PROT_WRITE != 0 {
        f |= PTE_W;
    }
    if prot & PROT_EXEC != 0 {
        f |= PTE_X;
    }
    Some(f)
}

pub fn prot_from_leaf(pte: u64) -> usize {
    let mut p = 0;
    if pte & PTE_R != 0 {
        p |= PROT_READ;
    }
    if pte & PTE_W != 0 {
        p |= PROT_WRITE;
    }
    if pte & PTE_X != 0 {
        p |= PROT_EXEC;
    }
    p
}

/// Map one user 4 KiB page. Fails without leaving a half-built mapping if the
/// address is invalid/occupied or a page-table page cannot be allocated.
pub fn map_user(root: usize, va: usize, pa: usize, flags: u64) -> Result<(), isize> {
    if va & (PAGE_SIZE - 1) != 0 || pa & (PAGE_SIZE - 1) != 0 || va >> 38 != 0 {
        return Err(ERR_INVAL);
    }
    let vpn2 = (va >> 30) & 0x1ff;
    let vpn1 = (va >> 21) & 0x1ff;
    let vpn0 = (va >> 12) & 0x1ff;
    if vpn2 == 2 {
        return Err(ERR_INVAL); // never replace the kernel identity leaf
    }
    let mut created: [Option<usize>; 2] = [None, None];
    let mut table = root;
    for (level, idx) in [vpn2, vpn1].into_iter().enumerate() {
        let pte = read_pte(table, idx);
        if pte & PTE_V == 0 {
            let Some(child_ppn) = alloc_raw_page() else {
                for ppn in created.into_iter().flatten() {
                    raw_free(ppn);
                }
                return Err(ERR_NOMEM);
            };
            created[level] = Some(child_ppn);
            let next = page_addr(child_ppn);
            // PTEs store physical page numbers, not arena indices.
            let child_pa = page_addr(child_ppn);
            write_pte(table, idx, (((child_pa >> 12) as u64) << 10) | PTE_V);
            table = next;
        } else if is_leaf(pte) {
            for ppn in created.into_iter().flatten() {
                raw_free(ppn);
            }
            return Err(ERR_INVAL);
        } else {
            table = pte_pa(pte);
        }
    }
    if read_pte(table, vpn0) & PTE_V != 0 {
        for ppn in created.into_iter().flatten() {
            raw_free(ppn);
        }
        return Err(ERR_INVAL);
    }
    write_pte(table, vpn0, (((pa >> 12) as u64) << 10) | flags);
    Ok(())
}

fn find_leaf(root: usize, va: usize) -> Option<(usize, usize, u64)> {
    if va >> 38 != 0 {
        return None;
    }
    let e2 = read_pte(root, (va >> 30) & 0x1ff);
    if e2 & PTE_V == 0 || is_leaf(e2) {
        return None;
    }
    let l1 = pte_pa(e2);
    let e1 = read_pte(l1, (va >> 21) & 0x1ff);
    if e1 & PTE_V == 0 || is_leaf(e1) {
        return None;
    }
    let l0 = pte_pa(e1);
    let idx = (va >> 12) & 0x1ff;
    let leaf = read_pte(l0, idx);
    if leaf & PTE_V == 0 || !is_leaf(leaf) {
        return None;
    }
    Some((l0, idx, leaf))
}

/// Remove one user mapping and return the mapped physical address and PTE.
/// Page-table pages left empty by the removal are returned to the arena, so
/// repeated map/unmap churn cannot leak the page-table pool.
pub fn unmap_user(root: usize, va: usize) -> Option<(usize, u64)> {
    if va & (PAGE_SIZE - 1) != 0 || va >> 38 != 0 {
        return None;
    }
    let vpn2 = (va >> 30) & 0x1ff;
    let vpn1 = (va >> 21) & 0x1ff;
    let vpn0 = (va >> 12) & 0x1ff;
    let e2 = read_pte(root, vpn2);
    if e2 & PTE_V == 0 || is_leaf(e2) {
        return None;
    }
    let l1 = pte_pa(e2);
    let e1 = read_pte(l1, vpn1);
    if e1 & PTE_V == 0 || is_leaf(e1) {
        return None;
    }
    let l0 = pte_pa(e1);
    let leaf = read_pte(l0, vpn0);
    if leaf & PTE_V == 0 || !is_leaf(leaf) || leaf & PTE_U == 0 {
        return None;
    }
    write_pte(l0, vpn0, 0);
    if table_is_empty(l0) {
        write_pte(l1, vpn1, 0);
        raw_free(page_index(l0));
        if table_is_empty(l1) {
            write_pte(root, vpn2, 0);
            raw_free(page_index(l1));
        }
    }
    Some((pte_pa(leaf), leaf))
}

fn table_is_empty(table: usize) -> bool {
    for i in 0..512 {
        if read_pte(table, i) & PTE_V != 0 {
            return false;
        }
    }
    true
}

/// Read a user leaf without changing it.
pub fn user_leaf(root: usize, va: usize) -> Option<(usize, u64)> {
    if va & (PAGE_SIZE - 1) != 0 {
        return None;
    }
    let (_, _, leaf) = find_leaf(root, va)?;
    if leaf & PTE_U == 0 {
        return None;
    }
    Some((pte_pa(leaf), leaf))
}

/// Replace protection bits of an existing user leaf.
pub fn protect_user(root: usize, va: usize, new_flags: u64) -> bool {
    if va & (PAGE_SIZE - 1) != 0 {
        return false;
    }
    let Some((table, idx, leaf)) = find_leaf(root, va) else {
        return false;
    };
    if leaf & PTE_U == 0 {
        return false;
    }
    let keep = (1u64 << 54) - 1 & !(PTE_R | PTE_W | PTE_X | PTE_U);
    let updated = (leaf & keep) | (new_flags & (PTE_R | PTE_W | PTE_X | PTE_U | PTE_A | PTE_D));
    write_pte(table, idx, updated);
    true
}

/// Destroy an address space, releasing user frames and all page-table pages.
pub fn destroy_address_space(root: usize) {
    for i2 in 0..512usize {
        if i2 == 2 {
            continue; // kernel identity leaf
        }
        let e2 = read_pte(root, i2);
        if e2 & PTE_V == 0 || is_leaf(e2) {
            continue;
        }
        let l1 = pte_pa(e2);
        for i1 in 0..512usize {
            let e1 = read_pte(l1, i1);
            if e1 & PTE_V == 0 || is_leaf(e1) {
                continue;
            }
            let l0 = pte_pa(e1);
            for i0 in 0..512usize {
                let leaf = read_pte(l0, i0);
                if leaf & PTE_V == 0 {
                    continue;
                }
                let pa = pte_pa(leaf);
                let ppn = page_index(pa);
                unsafe {
                    if ppn >= ARENA_PAGES || !PAGE_USED[ppn] {
                        panic!("destroy_as: dangling leaf");
                    }
                    if PAGE_IS_FRAME[ppn] {
                        if leaf & PTE_X != 0 {
                            frame_exec_map_dec(ppn);
                        }
                        frame_ref_dec(ppn);
                    } else {
                        raw_free(ppn);
                    }
                }
            }
            // l0 is a page-table raw page owned by this address space.
            raw_free(page_index(l0));
        }
        // l1 is a page-table raw page owned by this address space.
        raw_free(page_index(l1));
    }
    // root is a page-table raw page owned by this address space.
    raw_free(page_index(root));
}

/// Translate a user virtual address, enforcing U and the requested access.
pub fn translate_user(root: usize, va: usize, write: bool) -> Option<usize> {
    let (_, _, leaf) = find_leaf(root, va)?;
    if leaf & PTE_U == 0 {
        return None;
    }
    if write {
        if leaf & PTE_W == 0 {
            return None;
        }
    } else if leaf & PTE_R == 0 {
        return None;
    }
    Some(pte_pa(leaf) + (va & (PAGE_SIZE - 1)))
}

/// Check that a user address has an executable U mapping (instruction fetch).
pub fn translate_user_exec(root: usize, va: usize) -> Option<usize> {
    let (_, _, leaf) = find_leaf(root, va)?;
    if leaf & PTE_U == 0 || leaf & PTE_X == 0 {
        return None;
    }
    Some(pte_pa(leaf) + (va & (PAGE_SIZE - 1)))
}

/// Check a user range by validating one byte per page. Every byte of a page
/// shares one leaf PTE, so this is equivalent to a per-byte walk while keeping
/// the syscall's time under `KERNEL_LOCK` independent of the copy length.
pub fn user_range_ok(root: usize, ptr: usize, len: usize, write: bool) -> bool {
    if ptr.checked_add(len).is_none() {
        return false;
    }
    let mut off = 0usize;
    while off < len {
        let va = ptr + off;
        if translate_user(root, va, write).is_none() {
            return false;
        }
        off += PAGE_SIZE - (va & (PAGE_SIZE - 1));
    }
    true
}

/// Bytes of `len` that still fit in the page containing `va`.
pub fn page_run(va: usize, len: usize) -> usize {
    core::cmp::min(PAGE_SIZE - (va & (PAGE_SIZE - 1)), len)
}

pub fn copy_from_user(root: usize, ptr: usize, out: &mut [u8]) -> Result<(), ()> {
    if !user_range_ok(root, ptr, out.len(), false) {
        return Err(());
    }
    let mut off = 0usize;
    while off < out.len() {
        let va = ptr + off;
        let pa = translate_user(root, va, false).ok_or(())?;
        let n = page_run(va, out.len() - off);
        for i in 0..n {
            out[off + i] = unsafe { read_volatile((pa + i) as *const u8) };
        }
        off += n;
    }
    Ok(())
}

pub fn copy_to_user(root: usize, ptr: usize, data: &[u8]) -> Result<(), ()> {
    if !user_range_ok(root, ptr, data.len(), true) {
        return Err(());
    }
    let mut off = 0usize;
    while off < data.len() {
        let va = ptr + off;
        let pa = translate_user(root, va, true).ok_or(())?;
        let n = page_run(va, data.len() - off);
        for i in 0..n {
            unsafe { write_volatile((pa + i) as *mut u8, data[off + i]) };
        }
        off += n;
    }
    fence_rw();
    Ok(())
}

pub fn fence_rw() {
    unsafe { asm!("fence rw, rw", options(nostack)) };
}

pub fn fence_i() {
    unsafe { asm!("fence.i", options(nostack)) };
}

pub fn flush_local_tlb() {
    unsafe { asm!("sfence.vma", options(nostack)) };
}

/// Install a page-table root and invalidate non-global translations.
/// # Safety
/// `root` must be a live page table whose identity map covers this kernel.
pub unsafe fn switch_address_space(root: usize) {
    let satp = (8usize << 60) | (root >> 12);
    asm!("csrw satp, {}", "sfence.vma", in(reg) satp);
}

pub fn read_time() -> u64 {
    let t: u64;
    unsafe { asm!("rdtime {}", out(reg) t, options(nostack, nomem)) };
    t
}
