//! Address space, physical frame, frame donation bank, mapping/protection,
//! and device MMIO capability syscalls.

use super::*;
use crate::memory::*;
use aista_abi::*;

pub unsafe fn alloc_address_space_object(root: usize) -> Option<usize> {
    let mut free = None;
    for i in 0..MAX_AS {
        if !(*as_ptr(i)).used {
            free = Some(i);
            break;
        }
    }
    let idx = free?;
    let a = &mut *as_ptr(idx);
    a.used = true;
    a.gen = next_gen16(a.gen);
    a.refs = 1;
    a.root = root;
    a.attached = 0;
    Some(idx)
}

pub(crate) unsafe fn sys_as_create(cur: usize, auth_handle: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_AS as u32) {
        return e;
    }
    let Some(root) = create_user_root() else {
        return ERR_NOMEM;
    };
    let Some(as_idx) = alloc_address_space_object(root) else {
        // Destroy the full root + PLIC l1 table so no page-table page leaks.
        destroy_address_space(root);
        return ERR_NOMEM;
    };
    let slot = cap_alloc_locked(
        cur,
        KIND_AS,
        as_idx,
        (*as_ptr(as_idx)).gen,
        (RIGHT_MAP | RIGHT_UNMAP | RIGHT_PROTECT) as u32,
        NO_PARENT,
        false,
    );
    if slot < 0 {
        obj_ref_dec(KIND_AS, as_idx);
    }
    slot
}

pub(crate) unsafe fn sys_frame_alloc(cur: usize, auth_handle: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_FRAME as u32) {
        return e;
    }
    let Some(ppn) = alloc_frame_page() else {
        return ERR_NOMEM;
    };
    let slot = cap_alloc_locked(
        cur,
        KIND_FRAME,
        ppn,
        PAGE_GEN[ppn],
        (PROT_READ | PROT_WRITE | PROT_EXEC | RIGHT_DONATE) as u32,
        NO_PARENT,
        false,
    );
    if slot < 0 {
        obj_ref_dec(KIND_FRAME, ppn);
    }
    slot
}

pub(crate) unsafe fn sys_frame_donate(cur: usize, frame_handle: usize) -> isize {
    let cap = match lookup_rights(cur, frame_handle, KIND_FRAME, RIGHT_DONATE as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(frame_slot) = decode_handle(cur, frame_handle) else {
        return ERR_BADF;
    };
    let ppn = cap.idx as usize;
    if !bank_frame(ppn) {
        return ERR_BUSY;
    }
    // The reference formerly owned by this capability is now the bank's
    // reference. Do not decrement it: clear the handle and advance its stamp.
    let t = &mut *task_ptr(cur);
    t.caps[frame_slot] = EMPTY_CAP;
    bump_stamp(cur, frame_slot);
    0
}

pub(crate) unsafe fn sys_frame_write(
    cur: usize,
    frame_handle: usize,
    ptr: usize,
    len: usize,
    offset: usize,
) -> isize {
    let cap = match lookup_rights(cur, frame_handle, KIND_FRAME, RIGHT_WRITE as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    if len > PAGE_SIZE || offset > PAGE_SIZE - len {
        return ERR_INVAL;
    }
    let Some(root) = task_root(cur) else {
        return ERR_FAULT;
    };
    let dst = page_addr(cap.idx as usize) + offset;
    if copy_from_user_to_pa(root, ptr, dst, len).is_err() {
        return ERR_FAULT;
    }
    0
}

pub(crate) unsafe fn sys_map(
    cur: usize,
    hart: usize,
    as_handle: usize,
    frame_handle: usize,
    va: usize,
    prot: usize,
) -> isize {
    let as_cap = match lookup_rights(cur, as_handle, KIND_AS, RIGHT_MAP as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let frame_cap = match lookup_rights(cur, frame_handle, KIND_FRAME, 0) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(flags) = user_pte_flags(prot) else {
        return ERR_INVAL;
    };
    if (prot as u32) & !frame_cap.rights != 0 {
        return ERR_PERM;
    }
    let as_idx = as_cap.idx as usize;
    let root = (*as_ptr(as_idx)).root;
    let ppn = frame_cap.idx as usize;
    match map_user(root, va, page_addr(ppn), flags) {
        Ok(()) => {
            frame_ref_inc(ppn);
            crate::tlb_shootdown_locked(hart);
            0
        }
        Err(e) => e,
    }
}

pub(crate) unsafe fn sys_unmap(cur: usize, hart: usize, as_handle: usize, va: usize) -> isize {
    let as_cap = match lookup_rights(cur, as_handle, KIND_AS, RIGHT_UNMAP as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let as_idx = as_cap.idx as usize;
    let root = (*as_ptr(as_idx)).root;
    let Some((pa, old_leaf, reclaimed_pts)) = unmap_user(root, va) else {
        return ERR_NOENT;
    };
    // Retire remote leaf and paging-structure TLB entries before returning
    // either empty intermediate page tables or the mapped frame to the arena.
    crate::tlb_shootdown_locked(hart);
    finish_reclaimed_pts(reclaimed_pts);
    if old_leaf & PTE_IO == 0 {
        let ppn = page_index(pa);
        if ppn < ARENA_PAGES && PAGE_USED[ppn] && PAGE_IS_FRAME[ppn] {
            frame_ref_dec(ppn);
        }
    }
    0
}

pub(crate) unsafe fn sys_protect(
    cur: usize,
    hart: usize,
    as_handle: usize,
    va: usize,
    prot: usize,
) -> isize {
    let as_cap = match lookup_rights(cur, as_handle, KIND_AS, RIGHT_PROTECT as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(flags) = user_pte_flags(prot) else {
        return ERR_INVAL;
    };
    let as_idx = as_cap.idx as usize;
    let root = (*as_ptr(as_idx)).root;
    let Some((_pa, leaf)) = user_leaf(root, va) else {
        return ERR_NOENT;
    };
    let current = prot_from_leaf(leaf);
    if prot & !current != 0 {
        return ERR_PERM;
    }
    if !protect_user(root, va, flags) {
        return ERR_NOENT;
    }
    crate::tlb_shootdown_locked(hart);
    0
}

/// Derive a device-MMIO capability from bootstrap authority. The allocatable
/// window is deliberately restricted to low device MMIO, disjoint from RAM
/// and from the PLIC pages retained for kernel use.
pub(crate) unsafe fn sys_mmio_create(
    cur: usize,
    auth_handle: usize,
    base: usize,
    pages: usize,
) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_MMIO as u32) {
        return e;
    }
    const MMIO_LOW: usize = 0x1000_0000;
    const MMIO_HIGH: usize = 0x4000_0000;
    if base & (PAGE_SIZE - 1) != 0 || pages == 0 || pages > 8 {
        return ERR_INVAL;
    }
    let Some(end) = base.checked_add(pages * PAGE_SIZE) else {
        return ERR_INVAL;
    };
    if base < MMIO_LOW || end > MMIO_HIGH {
        return ERR_INVAL;
    }
    let mut free = None;
    for i in 0..MAX_MMIO {
        if !(*mmio_ptr(i)).used {
            free = Some(i);
            break;
        }
    }
    let Some(slot) = free else {
        return ERR_NOMEM;
    };
    let m = &mut *mmio_ptr(slot);
    *m = EMPTY_MMIO;
    m.used = true;
    m.gen = next_gen16(m.gen);
    m.refs = 1;
    m.base = base;
    m.pages = pages;
    let cap = cap_alloc_locked(
        cur,
        KIND_MMIO,
        slot,
        m.gen,
        (PROT_READ | PROT_WRITE) as u32,
        NO_PARENT,
        false,
    );
    if cap < 0 {
        obj_ref_dec(KIND_MMIO, slot);
    }
    cap
}

pub(crate) unsafe fn sys_mmio_map(
    cur: usize,
    hart: usize,
    as_handle: usize,
    mmio_handle: usize,
    va: usize,
    prot: usize,
) -> isize {
    let as_cap = match lookup_rights(cur, as_handle, KIND_AS, RIGHT_MAP as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let io_cap = match lookup_rights(cur, mmio_handle, KIND_MMIO, 0) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(flags) = user_pte_flags(prot) else {
        return ERR_INVAL;
    };
    if (prot as u32) & !io_cap.rights != 0 {
        return ERR_PERM;
    }
    if va & (PAGE_SIZE - 1) != 0 || va >> 38 != 0 {
        return ERR_INVAL;
    }
    let m = &*mmio_ptr(io_cap.idx as usize);
    let bytes = m.pages * PAGE_SIZE;
    if m.base < 0x1000_0000
        || m.base
            .checked_add(bytes)
            .map_or(true, |end| end > 0x4000_0000)
    {
        return ERR_INVAL;
    }
    if va
        .checked_add(bytes)
        .map_or(true, |end| end > (1usize << 38))
    {
        return ERR_INVAL;
    }
    let root = (*as_ptr(as_cap.idx as usize)).root;
    let mut mapped = 0usize;
    while mapped < m.pages {
        let offset = mapped * PAGE_SIZE;
        match map_user_io(root, va + offset, m.base + offset, flags) {
            Ok(()) => mapped += 1,
            Err(e) => {
                // Roll back the prefix cleanly and reclaim any empty page tables.
                let mut reclaimed_all = [[None::<usize>; 2]; 8];
                for done in 0..mapped {
                    if let Some((_, _, pts)) = unmap_user(root, va + done * PAGE_SIZE) {
                        reclaimed_all[done] = pts;
                    }
                }
                if mapped != 0 {
                    crate::tlb_shootdown_locked(hart);
                    for done in 0..mapped {
                        finish_reclaimed_pts(reclaimed_all[done]);
                    }
                }
                return e;
            }
        }
    }
    crate::tlb_shootdown_locked(hart);
    0
}

/// Return the physical DMA bus address of a writable Frame capability.
/// Strictly gated by `RIGHT_DMA` on an authority capability so ordinary tasks
/// remain completely isolated from physical addresses.
pub(crate) unsafe fn sys_frame_dma_addr(
    cur: usize,
    auth_handle: usize,
    frame_handle: usize,
) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_DMA as u32) {
        return e;
    }
    let fcap = match lookup_rights(
        cur,
        frame_handle,
        KIND_FRAME,
        (PROT_READ | PROT_WRITE) as u32,
    ) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let ppn = fcap.idx as usize;
    if ppn >= ARENA_PAGES || !PAGE_USED[ppn] || !PAGE_IS_FRAME[ppn] {
        return ERR_BADF;
    }
    page_addr(ppn) as isize
}
