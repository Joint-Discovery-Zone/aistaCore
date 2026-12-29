//! User-supplied Untyped memory regions and atomic object retyping.
//!
//! An `Untyped` capability owns a contiguous range of physical pages carved
//! from the physical arena. Holders with `RIGHT_RETYPE` may subdivide it into
//! child `Untyped` capabilities or retype pages directly into `Frame`,
//! `AddressSpace` (2 PT pages), `Endpoint` (4 per 4 KiB slab page), or
//! `Notification` (8 per 4 KiB slab page). Every failure rolls back completely,
//! and destroying the last capability reference reclaims all unused pages and
//! releases open slab references deterministically.

use super::*;
use crate::memory::*;
use aista_abi::*;

pub const MAX_UNTYPED_CREATE_PAGES: usize = 64;
const ENDPOINTS_PER_SLAB_PAGE: u8 = 4;
const NOTIFS_PER_SLAB_PAGE: u8 = 8;

unsafe fn alloc_untyped_object(base_ppn: usize, total_pages: usize) -> Option<usize> {
    for i in 0..MAX_UNTYPED {
        let u = &mut *untyped_ptr(i);
        if !u.used {
            u.used = true;
            u.gen = next_gen16(u.gen);
            u.refs = 1;
            u.base_ppn = base_ppn as u16;
            u.total_pages = total_pages as u16;
            u.cursor = 0;
            u.ep_slab_ppn = NO_OBJ;
            u.ep_slab_rem = 0;
            u.notif_slab_ppn = NO_OBJ;
            u.notif_slab_rem = 0;
            return Some(i);
        }
    }
    None
}

/// Reclaim all un-retyped raw pages and drop any open slab-page references
/// when the final reference to an Untyped object disappears.
pub(crate) unsafe fn finalize_untyped_locked(idx: usize) {
    let u = &mut *untyped_ptr(idx);
    let base = u.base_ppn as usize;
    let cursor = u.cursor as usize;
    let total = u.total_pages as usize;
    let ep_slab = u.ep_slab_ppn;
    let notif_slab = u.notif_slab_ppn;
    u.used = false;
    u.gen = next_gen16(u.gen);
    u.refs = 0;
    u.base_ppn = 0;
    u.total_pages = 0;
    u.cursor = 0;
    u.ep_slab_ppn = NO_OBJ;
    u.ep_slab_rem = 0;
    u.notif_slab_ppn = NO_OBJ;
    u.notif_slab_rem = 0;

    for p in (base + cursor)..(base + total) {
        raw_free(p);
    }
    if ep_slab != NO_OBJ {
        slab_ref_dec(ep_slab as usize);
    }
    if notif_slab != NO_OBJ {
        slab_ref_dec(notif_slab as usize);
    }
}

/// Count un-retyped pages currently reserved inside live Untyped objects.
pub(crate) unsafe fn untyped_pages_reserved() -> usize {
    let mut sum = 0usize;
    for i in 0..MAX_UNTYPED {
        let u = &*untyped_ptr(i);
        if u.used {
            sum += (u.total_pages - u.cursor) as usize;
        }
    }
    sum
}

pub(crate) unsafe fn sys_untyped_create(cur: usize, auth_handle: usize, pages: usize) -> isize {
    if let Err(e) = lookup_rights(
        cur,
        auth_handle,
        KIND_AUTHORITY,
        RIGHT_ALLOC_UNTYPED as u32,
    ) {
        return e;
    }
    if pages == 0 || pages > MAX_UNTYPED_CREATE_PAGES {
        return ERR_INVAL;
    }
    let Some(base_ppn) = alloc_contiguous_raw_pages(pages) else {
        return ERR_NOMEM;
    };
    let Some(uidx) = alloc_untyped_object(base_ppn, pages) else {
        for p in base_ppn..(base_ppn + pages) {
            raw_free(p);
        }
        return ERR_NOMEM;
    };
    let handle = cap_alloc_locked(
        cur,
        KIND_UNTYPED,
        uidx,
        (*untyped_ptr(uidx)).gen,
        (RIGHT_RETYPE | RIGHT_DONATE) as u32,
        NO_PARENT,
        false,
    );
    if handle < 0 {
        obj_ref_dec(KIND_UNTYPED, uidx);
    }
    handle
}

pub(crate) unsafe fn sys_untyped_retype(
    cur: usize,
    untyped_handle: usize,
    obj_kind: usize,
    param: usize,
) -> isize {
    let ucap = match lookup_rights(cur, untyped_handle, KIND_UNTYPED, RIGHT_RETYPE as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(parent_slot) = decode_handle(cur, untyped_handle) else {
        return ERR_BADF;
    };
    let parent_stamp = CAP_STAMPS[cur][parent_slot];
    let parent_link = (cur as u16, parent_slot as u16, parent_stamp);

    // Ensure the caller has a free cap slot before carving any backing pages.
    if !(0..MAX_CAPS).any(|s| !(*task_ptr(cur)).caps[s].valid) {
        return ERR_NOMEM;
    }

    let uidx = ucap.idx as usize;
    let remaining = ((*untyped_ptr(uidx)).total_pages - (*untyped_ptr(uidx)).cursor) as usize;

    match obj_kind {
        OBJ_FRAME => {
            if param != 0 {
                return ERR_INVAL;
            }
            if remaining < 1 {
                return ERR_NOMEM;
            }
            let u = &mut *untyped_ptr(uidx);
            let ppn = (u.base_ppn + u.cursor) as usize;
            let Some(gen) = promote_raw_to_frame(ppn) else {
                return ERR_NOMEM;
            };
            u.cursor += 1;
            let handle = cap_alloc_locked(
                cur,
                KIND_FRAME,
                ppn,
                gen,
                (PROT_READ | PROT_WRITE | PROT_EXEC | RIGHT_DONATE) as u32,
                parent_link,
                false,
            );
            if handle < 0 {
                // Unreachable after free-slot check; drop ref safely if triggered.
                frame_ref_dec(ppn);
            }
            handle
        }
        OBJ_UNTYPED => {
            if param == 0 || param > MAX_UNTYPED_CREATE_PAGES {
                return ERR_INVAL;
            }
            if remaining < param {
                return ERR_NOMEM;
            }
            let sub_base = ((*untyped_ptr(uidx)).base_ppn + (*untyped_ptr(uidx)).cursor) as usize;
            let Some(child_idx) = alloc_untyped_object(sub_base, param) else {
                return ERR_NOMEM;
            };
            (*untyped_ptr(uidx)).cursor += param as u16;
            let handle = cap_alloc_locked(
                cur,
                KIND_UNTYPED,
                child_idx,
                (*untyped_ptr(child_idx)).gen,
                (RIGHT_RETYPE | RIGHT_DONATE) as u32,
                parent_link,
                false,
            );
            if handle < 0 {
                obj_ref_dec(KIND_UNTYPED, child_idx);
            }
            handle
        }
        OBJ_AS => {
            if param != 0 {
                return ERR_INVAL;
            }
            if remaining < 2 {
                return ERR_NOMEM;
            }
            // Check AS table availability before carving pages from untyped.
            if !(0..MAX_AS).any(|i| !(*as_ptr(i)).used) {
                return ERR_NOMEM;
            }
            let u = &mut *untyped_ptr(uidx);
            let root_ppn = (u.base_ppn + u.cursor) as usize;
            let l1_ppn = root_ppn + 1;
            u.cursor += 2;
            let root = create_user_root_with_pages(root_ppn, l1_ppn);
            let Some(as_idx) = alloc_address_space_object(root) else {
                destroy_address_space(root);
                return ERR_NOMEM;
            };
            let handle = cap_alloc_locked(
                cur,
                KIND_AS,
                as_idx,
                (*as_ptr(as_idx)).gen,
                (RIGHT_MAP | RIGHT_UNMAP | RIGHT_PROTECT) as u32,
                parent_link,
                false,
            );
            if handle < 0 {
                obj_ref_dec(KIND_AS, as_idx);
            }
            handle
        }
        OBJ_ENDPOINT => {
            if param != 0 {
                return ERR_INVAL;
            }
            // Check endpoint pool slot before consuming slab capacity.
            if !(0..MAX_ENDPOINTS).any(|i| !(*endpoint_ptr(i)).used) {
                return ERR_NOMEM;
            }
            let u = &mut *untyped_ptr(uidx);
            let slab_ppn = if u.ep_slab_rem > 0 {
                let p = u.ep_slab_ppn as usize;
                slab_ref_inc(p);
                u.ep_slab_rem -= 1;
                if u.ep_slab_rem == 0 {
                    u.ep_slab_ppn = NO_OBJ;
                    slab_ref_dec(p); // release untyped's open-slab hold
                }
                p
            } else {
                if remaining < 1 {
                    return ERR_NOMEM;
                }
                let p = (u.base_ppn + u.cursor) as usize;
                u.cursor += 1;
                if ENDPOINTS_PER_SLAB_PAGE > 1 {
                    // 1 ref for this new endpoint + 1 ref for untyped's open slab.
                    slab_page_init(p, 2);
                    u.ep_slab_ppn = p as u16;
                    u.ep_slab_rem = ENDPOINTS_PER_SLAB_PAGE - 1;
                } else {
                    slab_page_init(p, 1);
                }
                p
            };
            let ep = match alloc_endpoint_object_backed(slab_ppn as u16) {
                Ok(v) => v,
                Err(e) => {
                    slab_ref_dec(slab_ppn);
                    return e;
                }
            };
            let handle = cap_alloc_locked(
                cur,
                KIND_ENDPOINT,
                ep,
                (*endpoint_ptr(ep)).gen,
                (RIGHT_SEND | RIGHT_RECV) as u32,
                parent_link,
                false,
            );
            if handle < 0 {
                obj_ref_dec(KIND_ENDPOINT, ep);
            }
            handle
        }
        OBJ_NOTIFICATION => {
            if param != 0 {
                return ERR_INVAL;
            }
            if !(0..MAX_NOTIFICATIONS).any(|i| !(*notification_ptr(i)).used) {
                return ERR_NOMEM;
            }
            let u = &mut *untyped_ptr(uidx);
            let slab_ppn = if u.notif_slab_rem > 0 {
                let p = u.notif_slab_ppn as usize;
                slab_ref_inc(p);
                u.notif_slab_rem -= 1;
                if u.notif_slab_rem == 0 {
                    u.notif_slab_ppn = NO_OBJ;
                    slab_ref_dec(p);
                }
                p
            } else {
                if remaining < 1 {
                    return ERR_NOMEM;
                }
                let p = (u.base_ppn + u.cursor) as usize;
                u.cursor += 1;
                if NOTIFS_PER_SLAB_PAGE > 1 {
                    slab_page_init(p, 2);
                    u.notif_slab_ppn = p as u16;
                    u.notif_slab_rem = NOTIFS_PER_SLAB_PAGE - 1;
                } else {
                    slab_page_init(p, 1);
                }
                p
            };
            let n = match alloc_notification_object_backed(NO_IRQ, slab_ppn as u16) {
                Ok(v) => v,
                Err(e) => {
                    slab_ref_dec(slab_ppn);
                    return e;
                }
            };
            let handle = cap_alloc_locked(
                cur,
                KIND_NOTIFICATION,
                n,
                (*notification_ptr(n)).gen,
                (RIGHT_NOTIFY | RIGHT_WAIT) as u32,
                parent_link,
                false,
            );
            if handle < 0 {
                obj_ref_dec(KIND_NOTIFICATION, n);
            }
            handle
        }
        _ => ERR_INVAL,
    }
}
