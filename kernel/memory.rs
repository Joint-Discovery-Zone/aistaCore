//! Physical frame allocator, Sv39 address spaces, page-table reclamation,
//! and page-wise verified user-memory copies.
//!
//! All memory is identity-addressable in S-mode. Frame pages are reference
//! counted; page-table pages are raw pages owned by exactly one address space
//! and reclaimed eagerly on `unmap_user` (once empty) and `destroy_address_space`.
#![allow(static_mut_refs)]

pub use crate::arch::mmu::*;
use aista_abi::*;
use core::ptr::addr_of;

pub const ARENA_PAGES: usize = 512;

#[repr(C, align(4096))]
struct Arena([u8; ARENA_PAGES * PAGE_SIZE]);
static mut ARENA: Arena = Arena([0; ARENA_PAGES * PAGE_SIZE]);

pub static mut PAGE_USED: [bool; ARENA_PAGES] = [false; ARENA_PAGES];
pub static mut PAGE_IS_FRAME: [bool; ARENA_PAGES] = [false; ARENA_PAGES];
pub static mut PAGE_REFS: [u16; ARENA_PAGES] = [0; ARENA_PAGES];
/// Frames whose sole reference has been transferred from a user capability
/// into the kernel's bounded reuse bank. Never contains mapped or aliased frames.
pub static mut FRAME_BANK: [bool; ARENA_PAGES] = [false; ARENA_PAGES];
pub static mut PAGE_GEN: [u16; ARENA_PAGES] = [0; ARENA_PAGES];
/// Explicit accounting of live page-table raw pages owned by user address spaces.
pub static mut PT_PAGES_USED: usize = 0;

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
    if n == 0 {
        1
    } else {
        n
    }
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
    }
}

fn alloc_pt_page() -> Option<usize> {
    let ppn = alloc_raw_page()?;
    unsafe { PT_PAGES_USED += 1 };
    Some(ppn)
}

pub fn free_pt_page(ppn: usize) {
    raw_free(ppn);
    unsafe {
        if PT_PAGES_USED == 0 {
            panic!("free_pt_page: underflow");
        }
        PT_PAGES_USED -= 1;
    }
}

/// Allocate a Frame page with its first reference owned by the new cap.
pub fn alloc_frame_page() -> Option<usize> {
    unsafe {
        // User-donated frames are consumed before kernel-owned arena pages.
        for i in 0..ARENA_PAGES {
            if FRAME_BANK[i] {
                if !PAGE_USED[i] || !PAGE_IS_FRAME[i] || PAGE_REFS[i] != 1 {
                    panic!("alloc_frame_page: bad banked frame");
                }
                FRAME_BANK[i] = false;
                PAGE_GEN[i] = next_generation(PAGE_GEN[i]);
                zero_page(i);
                return Some(i);
            }
        }
        for i in 0..ARENA_PAGES {
            if !PAGE_USED[i] {
                PAGE_USED[i] = true;
                PAGE_IS_FRAME[i] = true;
                PAGE_REFS[i] = 1;
                PAGE_GEN[i] = next_generation(PAGE_GEN[i]);
                zero_page(i);
                return Some(i);
            }
        }
    }
    None
}

/// Allocate a contiguous run of `count` physical pages from the arena (used
/// by `KIND_UNTYPED` memory objects). Returns the starting PPN or None.
pub fn alloc_contiguous_raw_pages(count: usize) -> Option<usize> {
    if count == 0 || count > ARENA_PAGES {
        return None;
    }
    unsafe {
        let mut run = 0usize;
        let mut start = 0usize;
        for i in 0..ARENA_PAGES {
            if !PAGE_USED[i] {
                if run == 0 {
                    start = i;
                }
                run += 1;
                if run == count {
                    for p in start..(start + count) {
                        PAGE_USED[p] = true;
                        PAGE_IS_FRAME[p] = false;
                        PAGE_REFS[p] = 0;
                        PAGE_GEN[p] = next_generation(PAGE_GEN[p]);
                        zero_page(p);
                    }
                    return Some(start);
                }
            } else {
                run = 0;
            }
        }
    }
    None
}

/// Promote a raw page owned by an Untyped object into a reference-counted Frame.
pub fn promote_raw_to_frame(ppn: usize) -> Option<u16> {
    unsafe {
        if ppn >= ARENA_PAGES || !PAGE_USED[ppn] || PAGE_IS_FRAME[ppn] {
            return None;
        }
        PAGE_IS_FRAME[ppn] = true;
        PAGE_REFS[ppn] = 1;
        PAGE_GEN[ppn] = next_generation(PAGE_GEN[ppn]);
        zero_page(ppn);
        Some(PAGE_GEN[ppn])
    }
}

/// Initialize an Untyped-carved backing slab page with explicit reference count.
pub fn slab_page_init(ppn: usize, initial_refs: u16) {
    unsafe {
        if ppn >= ARENA_PAGES || !PAGE_USED[ppn] || PAGE_IS_FRAME[ppn] {
            panic!("slab_page_init: bad page");
        }
        PAGE_REFS[ppn] = initial_refs;
    }
}

pub fn slab_ref_inc(ppn: usize) {
    unsafe {
        if ppn >= ARENA_PAGES || !PAGE_USED[ppn] || PAGE_IS_FRAME[ppn] {
            panic!("slab_ref_inc: bad page");
        }
        PAGE_REFS[ppn] = PAGE_REFS[ppn].checked_add(1).expect("slab refs overflow");
    }
}

pub fn slab_ref_dec(ppn: usize) {
    unsafe {
        if ppn >= ARENA_PAGES || !PAGE_USED[ppn] || PAGE_IS_FRAME[ppn] || PAGE_REFS[ppn] == 0 {
            panic!("slab_ref_dec: bad page");
        }
        PAGE_REFS[ppn] -= 1;
        if PAGE_REFS[ppn] == 0 {
            PAGE_USED[ppn] = false;
        }
    }
}

/// Build a user root page table from two pre-allocated raw pages supplied by
/// an Untyped capability. `destroy_address_space` frees them via `free_pt_page`.
pub fn create_user_root_with_pages(root_ppn: usize, l1_ppn: usize) -> usize {
    unsafe {
        if root_ppn >= ARENA_PAGES
            || l1_ppn >= ARENA_PAGES
            || !PAGE_USED[root_ppn]
            || !PAGE_USED[l1_ppn]
            || PAGE_IS_FRAME[root_ppn]
            || PAGE_IS_FRAME[l1_ppn]
        {
            panic!("create_user_root_with_pages: bad pages");
        }
        zero_page(root_ppn);
        zero_page(l1_ppn);
        PT_PAGES_USED += 2;
    }
    let root = page_addr(root_ppn);
    let l1 = page_addr(l1_ppn);
    write_pte(l1, 96, PLIC_IDENTITY_PTE);
    write_pte(l1, 97, PLIC_CONTEXT_PTE);
    write_pte(root, 0, (((l1 >> 12) as u64) << 10) | PTE_V);
    write_pte(root, 2, RAM_IDENTITY_PTE);
    root
}

/// Transfer a sole frame reference into the kernel reuse bank. Fails when
/// another cap or any mapping still aliases the physical page.
pub fn bank_frame(ppn: usize) -> bool {
    unsafe {
        if ppn >= ARENA_PAGES
            || !PAGE_USED[ppn]
            || !PAGE_IS_FRAME[ppn]
            || PAGE_REFS[ppn] != 1
            || FRAME_BANK[ppn]
        {
            return false;
        }
        FRAME_BANK[ppn] = true;
        true
    }
}

pub fn frame_ref_inc(ppn: usize) {
    unsafe {
        if ppn >= ARENA_PAGES || !PAGE_USED[ppn] || !PAGE_IS_FRAME[ppn] {
            panic!("frame_ref_inc: bad frame");
        }
        PAGE_REFS[ppn] = PAGE_REFS[ppn].checked_add(1).expect("frame refs overflow");
    }
}

/// Drop one Frame reference. The page returns to the allocator at zero.
pub fn frame_ref_dec(ppn: usize) {
    unsafe {
        if ppn >= ARENA_PAGES || !PAGE_USED[ppn] || !PAGE_IS_FRAME[ppn] || FRAME_BANK[ppn] {
            panic!("frame_ref_dec: bad frame");
        }
        PAGE_REFS[ppn] -= 1;
        if PAGE_REFS[ppn] == 0 {
            PAGE_USED[ppn] = false;
            PAGE_IS_FRAME[ppn] = false;
        }
    }
}

pub fn banked_frame_count() -> usize {
    let mut n = 0usize;
    unsafe {
        for i in 0..ARENA_PAGES {
            if FRAME_BANK[i] {
                n += 1;
            }
        }
    }
    n
}

/// Create an empty user page table with S-mode identity mappings for RAM and PLIC.
pub fn create_user_root() -> Option<usize> {
    let ppn = alloc_pt_page()?;
    let root = page_addr(ppn);
    // Two 2 MiB leaves cover PLIC priority, enable, and all four S-mode
    // contexts without exposing them to U-mode or blocking low MMIO windows.
    let Some(l1_ppn) = alloc_pt_page() else {
        free_pt_page(ppn);
        return None;
    };
    let l1 = page_addr(l1_ppn);
    write_pte(l1, 96, PLIC_IDENTITY_PTE);
    write_pte(l1, 97, PLIC_CONTEXT_PTE);
    write_pte(root, 0, (((l1 >> 12) as u64) << 10) | PTE_V);
    write_pte(root, 2, RAM_IDENTITY_PTE);
    Some(root)
}

/// Translate a user protection bit set into leaf PTE flags.
/// Enforces strict W^X: a user page may never be simultaneously writable and executable.
pub fn user_pte_flags(prot: usize) -> Option<u64> {
    let allowed = PROT_READ | PROT_WRITE | PROT_EXEC;
    if prot == 0 || prot & !allowed != 0 {
        return None;
    }
    if prot & PROT_WRITE != 0 && prot & PROT_READ == 0 {
        return None; // RISC-V reserved encoding: W=1,R=0
    }
    if prot & PROT_WRITE != 0 && prot & PROT_EXEC != 0 {
        return None; // W^X invariant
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

fn table_is_empty(table: usize) -> bool {
    for i in 0..512 {
        if read_pte(table, i) & PTE_V != 0 {
            return false;
        }
    }
    true
}

/// Map one user 4 KiB page. Fails atomically without leaving dangling parent
/// PTEs or leaking newly allocated intermediate page-table pages.
fn map_user_inner(root: usize, va: usize, pa: usize, flags: u64, io: bool) -> Result<(), isize> {
    if va & (PAGE_SIZE - 1) != 0 || pa & (PAGE_SIZE - 1) != 0 || va >> 38 != 0 {
        return Err(ERR_INVAL);
    }
    let vpn2 = (va >> 30) & 0x1ff;
    let vpn1 = (va >> 21) & 0x1ff;
    let vpn0 = (va >> 12) & 0x1ff;
    if vpn2 == 2 {
        return Err(ERR_INVAL); // never replace the kernel identity leaf
    }
    // Track (parent_table, parent_idx, child_ppn) so rollback zeroes parent
    // PTEs before freeing newly created intermediate tables.
    let mut created: [Option<(usize, usize, usize)>; 2] = [None, None];
    let rollback = |entries: [Option<(usize, usize, usize)>; 2]| {
        for entry in entries.into_iter().rev().flatten() {
            write_pte(entry.0, entry.1, 0);
            free_pt_page(entry.2);
        }
    };
    let mut table = root;
    for (level, idx) in [vpn2, vpn1].into_iter().enumerate() {
        let pte = read_pte(table, idx);
        if pte & PTE_V == 0 {
            #[cfg(aista_fault_suite)]
            if level == 1 && crate::objects::take_injected_fault(5) {
                rollback(created);
                return Err(ERR_NOMEM);
            }
            let Some(child_ppn) = alloc_pt_page() else {
                rollback(created);
                return Err(ERR_NOMEM);
            };
            created[level] = Some((table, idx, child_ppn));
            let child_pa = page_addr(child_ppn);
            write_pte(table, idx, (((child_pa >> 12) as u64) << 10) | PTE_V);
            table = child_pa;
        } else if is_leaf(pte) {
            rollback(created);
            return Err(ERR_INVAL);
        } else {
            table = pte_pa(pte);
        }
    }
    if read_pte(table, vpn0) & PTE_V != 0 {
        rollback(created);
        return Err(ERR_INVAL);
    }
    let tag = if io { PTE_IO } else { 0 };
    write_pte(table, vpn0, (((pa >> 12) as u64) << 10) | flags | tag);
    Ok(())
}

pub fn map_user(root: usize, va: usize, pa: usize, flags: u64) -> Result<(), isize> {
    map_user_inner(root, va, pa, flags, false)
}

pub fn map_user_io(root: usize, va: usize, pa: usize, flags: u64) -> Result<(), isize> {
    map_user_inner(root, va, pa, flags, true)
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

/// Remove one user mapping and unlink any intermediate page tables that became
/// completely empty. Returns `(pa, leaf, unlinked_pt_ppns)` so the caller can
/// complete a synchronous TLB shootdown before freeing the page-table pages.
pub fn unmap_user(root: usize, va: usize) -> Option<(usize, u64, [Option<usize>; 2])> {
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
    let mut reclaimed: [Option<usize>; 2] = [None, None];
    if table_is_empty(l0) {
        write_pte(l1, vpn1, 0);
        reclaimed[0] = Some(page_index(l0));
        // vpn2 == 0 holds S-only PLIC leaves in l1[96..97], so table_is_empty
        // naturally preserves it while empty user-only l1 tables are reclaimed.
        if vpn2 != 0 && table_is_empty(l1) {
            write_pte(root, vpn2, 0);
            reclaimed[1] = Some(page_index(l1));
        }
    }
    Some((pte_pa(leaf), leaf, reclaimed))
}

/// Free intermediate page tables unlinked by `unmap_user` after TLB shootdown.
pub fn finish_reclaimed_pts(reclaimed: [Option<usize>; 2]) {
    for ppn in reclaimed.into_iter().flatten() {
        free_pt_page(ppn);
    }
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
/// Caller must have switched away from `root` and completed TLB shootdown.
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
                if leaf & PTE_IO != 0 {
                    continue; // device mapping: no arena frame or page ownership
                }
                let ppn = page_index(pa);
                unsafe {
                    if ppn >= ARENA_PAGES || !PAGE_USED[ppn] {
                        panic!("destroy_as: dangling leaf");
                    }
                    if PAGE_IS_FRAME[ppn] {
                        frame_ref_dec(ppn);
                    } else {
                        raw_free(ppn);
                    }
                }
            }
            free_pt_page(page_index(l0));
        }
        free_pt_page(page_index(l1));
    }
    free_pt_page(page_index(root));
}

/// Translate a user virtual address, enforcing U and the requested access.
#[inline]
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
#[inline]
pub fn translate_user_exec(root: usize, va: usize) -> Option<usize> {
    let (_, _, leaf) = find_leaf(root, va)?;
    if leaf & PTE_U == 0 || leaf & PTE_X == 0 {
        return None;
    }
    Some(pte_pa(leaf) + (va & (PAGE_SIZE - 1)))
}

/// Verify an entire `[ptr, ptr + len)` user range by stepping page-by-page.
pub fn user_range_ok(root: usize, ptr: usize, len: usize, write: bool) -> bool {
    if len == 0 {
        return true;
    }
    if ptr.checked_add(len).is_none() {
        return false;
    }
    let mut off = 0usize;
    while off < len {
        let va = ptr + off;
        if translate_user(root, va, write).is_none() {
            return false;
        }
        let page_rem = PAGE_SIZE - (va & (PAGE_SIZE - 1));
        off += page_rem.min(len - off);
    }
    true
}

/// Copy bytes from verified user memory page-by-page (single walk per page).
pub fn copy_from_user(root: usize, ptr: usize, out: &mut [u8]) -> Result<(), ()> {
    let len = out.len();
    if len == 0 {
        return Ok(());
    }
    if ptr.checked_add(len).is_none() {
        return Err(());
    }
    // Validate every page first so an unmapped tail never partially mutates `out`.
    if !user_range_ok(root, ptr, len, false) {
        return Err(());
    }
    let mut off = 0usize;
    while off < len {
        let va = ptr + off;
        let pa = translate_user(root, va, false).ok_or(())?;
        let chunk = (PAGE_SIZE - (va & (PAGE_SIZE - 1))).min(len - off);
        unsafe {
            core::ptr::copy_nonoverlapping(pa as *const u8, out.as_mut_ptr().add(off), chunk);
        }
        off += chunk;
    }
    Ok(())
}

/// Copy bytes into verified user memory page-by-page with full pre-validation.
pub fn copy_to_user(root: usize, ptr: usize, data: &[u8]) -> Result<(), ()> {
    let len = data.len();
    if len == 0 {
        return Ok(());
    }
    if ptr.checked_add(len).is_none() {
        return Err(());
    }
    if !user_range_ok(root, ptr, len, true) {
        return Err(());
    }
    let mut off = 0usize;
    while off < len {
        let va = ptr + off;
        let pa = translate_user(root, va, true).ok_or(())?;
        let chunk = (PAGE_SIZE - (va & (PAGE_SIZE - 1))).min(len - off);
        unsafe {
            core::ptr::copy_nonoverlapping(data.as_ptr().add(off), pa as *mut u8, chunk);
        }
        off += chunk;
    }
    fence_rw();
    Ok(())
}

/// Copy bytes directly from verified user memory into a kernel-addressed frame.
pub fn copy_from_user_to_pa(root: usize, ptr: usize, dst_pa: usize, len: usize) -> Result<(), ()> {
    if len == 0 {
        return Ok(());
    }
    if ptr.checked_add(len).is_none() || !user_range_ok(root, ptr, len, false) {
        return Err(());
    }
    let mut off = 0usize;
    while off < len {
        let va = ptr + off;
        let pa = translate_user(root, va, false).ok_or(())?;
        let chunk = (PAGE_SIZE - (va & (PAGE_SIZE - 1))).min(len - off);
        unsafe {
            core::ptr::copy_nonoverlapping(pa as *const u8, (dst_pa + off) as *mut u8, chunk);
        }
        off += chunk;
    }
    fence_rw();
    Ok(())
}
