//! Address-space objects, physical frames and user mappings.
use super::*;
use core::ptr::{addr_of_mut, read_volatile, write_volatile};

pub(crate) static mut ADDRESS_SPACES: [AddressSpace; MAX_AS] = [EMPTY_AS; MAX_AS];

pub unsafe fn as_ptr(idx: usize) -> *mut AddressSpace {
    (addr_of_mut!(ADDRESS_SPACES) as *mut AddressSpace).add(idx)
}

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
    a.owner = NO_OBJ;
    Some(idx)
}

pub(crate) unsafe fn sys_as_create(cur: usize, auth_handle: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_AS as u32) {
        return e;
    }
    let Some(root) = create_user_root() else { return ERR_NOMEM };
    let Some(as_idx) = alloc_address_space_object(root) else {
        raw_free(page_index(root));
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
    let Some(ppn) = alloc_frame_page() else { return ERR_NOMEM };
    let slot = cap_alloc_locked(
        cur,
        KIND_FRAME,
        ppn,
        PAGE_GEN[ppn],
        (PROT_READ | PROT_WRITE | PROT_EXEC) as u32,
        NO_PARENT,
        false,
    );
    if slot < 0 {
        obj_ref_dec(KIND_FRAME, ppn);
    }
    slot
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
    if frame_exec_mapped(cap.idx as usize) {
        return ERR_BUSY; // cannot modify a frame while mapped executable
    }
    if len > PAGE_SIZE || offset > PAGE_SIZE - len {
        return ERR_INVAL;
    }
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    if !user_range_ok(root, ptr, len, false) {
        return ERR_FAULT;
    }
    let dst = page_addr(cap.idx as usize) + offset;
    let mut done = 0usize;
    while done < len {
        let va = ptr + done;
        let Some(src) = translate_user(root, va, false) else {
            return ERR_FAULT;
        };
        let n = page_run(va, len - done);
        for i in 0..n {
            let b = unsafe { read_volatile((src + i) as *const u8) };
            unsafe { write_volatile((dst + done + i) as *mut u8, b) };
        }
        done += n;
    }
    fence_rw();
    0
}

pub(crate) unsafe fn as_busy_error(cur: usize, hart: usize, as_idx: usize) -> Option<isize> {
    if crate::as_busy_other_hart(as_idx, hart, cur).is_some() {
        Some(ERR_BUSY)
    } else {
        None
    }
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
    let Some(flags) = user_pte_flags(prot) else { return ERR_INVAL };
    if (prot as u32) & !frame_cap.rights != 0 {
        return ERR_PERM;
    }
    let as_idx = as_cap.idx as usize;
    if let Some(e) = as_busy_error(cur, hart, as_idx) {
        return e;
    }
    let root = (*as_ptr(as_idx)).root;
    let ppn = frame_cap.idx as usize;
    if !frame_ref_inc(ppn) {
        return ERR_NOMEM;
    }
    match map_user(root, va, page_addr(ppn), flags) {
        Ok(()) => {
            if flags & PTE_X != 0 {
                frame_exec_map_inc(ppn);
            }
            if (*as_ptr(as_idx)).owner == cur as u16 {
                flush_local_tlb();
            }
            0
        }
        Err(e) => {
            frame_ref_dec(ppn);
            e
        }
    }
}

pub(crate) unsafe fn sys_unmap(cur: usize, hart: usize, as_handle: usize, va: usize) -> isize {
    let as_cap = match lookup_rights(cur, as_handle, KIND_AS, RIGHT_UNMAP as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let as_idx = as_cap.idx as usize;
    if let Some(e) = as_busy_error(cur, hart, as_idx) {
        return e;
    }
    let root = (*as_ptr(as_idx)).root;
    let Some((pa, old)) = unmap_user(root, va) else {
        return ERR_NOENT;
    };
    let ppn = page_index(pa);
    if ppn < ARENA_PAGES && PAGE_USED[ppn] {
        if PAGE_IS_FRAME[ppn] {
            if old & PTE_X != 0 {
                frame_exec_map_dec(ppn);
            }
            frame_ref_dec(ppn);
        } else {
            // Bootstrap image and stack pages are raw pages owned by exactly
            // one address space; unmapping them must return them to the arena.
            raw_free(ppn);
        }
    }
    if (*as_ptr(as_idx)).owner == cur as u16 {
        flush_local_tlb();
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
    let Some(flags) = user_pte_flags(prot) else { return ERR_INVAL };
    let as_idx = as_cap.idx as usize;
    if let Some(e) = as_busy_error(cur, hart, as_idx) {
        return e;
    }
    let root = (*as_ptr(as_idx)).root;
    let Some((pa, leaf)) = user_leaf(root, va) else {
        return ERR_NOENT;
    };
    let current = prot_from_leaf(leaf);
    if prot & !current != 0 {
        return ERR_PERM;
    }
    if !protect_user(root, va, flags) {
        return ERR_NOENT;
    }
    if leaf & PTE_X != 0 && flags & PTE_X == 0 {
        let ppn = page_index(pa);
        if ppn < ARENA_PAGES && PAGE_USED[ppn] && PAGE_IS_FRAME[ppn] {
            frame_exec_map_dec(ppn);
        }
    }
    if (*as_ptr(as_idx)).owner == cur as u16 {
        flush_local_tlb();
    }
    0
}
