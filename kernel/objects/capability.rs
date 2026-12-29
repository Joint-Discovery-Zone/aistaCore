//! Capability table management, 64-bit generation-tagged handles,
//! attenuation (`derive`), cross-task grant, deletion, and recursive revocation.

use super::*;
use aista_abi::*;

/// Tagged handles keep the slot in bits 0..7 and the per-slot generation in
/// bits 16..47. Bit 63 stays clear, so valid handles are non-negative `isize`.
const HANDLE_SLOT_MASK: usize = 0xff;
const HANDLE_RESERVED_MASK: usize = 0xff00;
const HANDLE_TAG_SHIFT: usize = 16;

pub(crate) fn bump_stamp(t: usize, s: usize) -> u32 {
    unsafe {
        let n = CAP_STAMPS[t][s].wrapping_add(1);
        let n = if n == 0 { 1 } else { n };
        CAP_STAMPS[t][s] = n;
        n
    }
}

#[inline]
pub(crate) unsafe fn encode_handle(slot: usize, stamp: u32) -> isize {
    (((stamp as usize) << HANDLE_TAG_SHIFT) | slot) as isize
}

/// Legacy numeric slot values are accepted only for the first installation in
/// a slot (`stamp == 1`). Every reuse requires the generation-tagged value
/// returned by creation, receive, or explicit resolve.
#[inline]
pub(crate) unsafe fn decode_handle(cur: usize, handle: usize) -> Option<usize> {
    let slot = handle & HANDLE_SLOT_MASK;
    if slot >= MAX_CAPS || handle & HANDLE_RESERVED_MASK != 0 {
        return None;
    }
    let tag = handle >> HANDLE_TAG_SHIFT;
    let stamp = CAP_STAMPS[cur][slot];
    if stamp == 0 {
        return None;
    }
    if tag == 0 {
        if stamp != 1 {
            return None;
        }
    } else if tag > u32::MAX as usize || tag as u32 != stamp {
        return None;
    }
    Some(slot)
}

#[inline]
pub(crate) unsafe fn lookup_cap_raw(cur: usize, handle: usize) -> Option<Cap> {
    let slot = decode_handle(cur, handle)?;
    let cap = (*task_ptr(cur)).caps[slot];
    if cap.valid {
        Some(cap)
    } else {
        None
    }
}

#[inline]
pub(crate) unsafe fn lookup_rights(
    cur: usize,
    handle: usize,
    kind: u8,
    required: u32,
) -> Result<Cap, isize> {
    let Some(cap) = lookup_cap_raw(cur, handle) else {
        return Err(ERR_BADF);
    };
    if cap.kind != kind || !object_alive(&cap) {
        return Err(ERR_BADF);
    }
    if cap.rights & required != required {
        return Err(ERR_PERM);
    }
    Ok(cap)
}

pub(crate) fn allowed_rights(kind: u8) -> Option<u32> {
    Some(match kind {
        KIND_AUTHORITY => RIGHT_AUTH_ALL as u32,
        KIND_ENDPOINT => (RIGHT_SEND | RIGHT_RECV) as u32,
        KIND_NOTIFICATION => (RIGHT_NOTIFY | RIGHT_WAIT) as u32,
        KIND_AS => (RIGHT_MAP | RIGHT_UNMAP | RIGHT_PROTECT) as u32,
        KIND_TASK => (RIGHT_TCTL | RIGHT_GRANT) as u32,
        KIND_FRAME => (PROT_READ | PROT_WRITE | PROT_EXEC | RIGHT_DONATE) as u32,
        KIND_MMIO => (PROT_READ | PROT_WRITE) as u32,
        KIND_UNTYPED => (RIGHT_RETYPE | RIGHT_DONATE) as u32,
        // Reply capabilities are non-derivable and non-grantable.
        KIND_REPLY => 0,
        _ => return None,
    })
}

pub(crate) unsafe fn cap_alloc_locked(
    task: usize,
    kind: u8,
    idx: usize,
    gen: u16,
    rights: u32,
    parent: (u16, u16, u32),
    add_ref: bool,
) -> isize {
    let slot = {
        let t = &*task_ptr(task);
        let mut found = None;
        for s in 0..MAX_CAPS {
            if !t.caps[s].valid {
                found = Some(s);
                break;
            }
        }
        match found {
            Some(s) => s,
            None => return ERR_NOMEM,
        }
    };
    let stamp = bump_stamp(task, slot);
    if add_ref {
        obj_ref_inc(kind, idx);
    }
    let t = &mut *task_ptr(task);
    t.caps[slot] = Cap {
        kind,
        valid: true,
        idx: idx as u16,
        gen,
        rights,
        parent_task: parent.0,
        parent_slot: parent.1,
        parent_stamp: parent.2,
    };
    encode_handle(slot, stamp)
}

/// Install a capability at an explicit receiver-chosen slot and return the
/// raw slot number (used by `SYS_CAP_GRANT` and `SYS_RECV_CAPS`).
pub(crate) unsafe fn cap_alloc_at_locked(
    task: usize,
    slot: usize,
    kind: u8,
    idx: usize,
    gen: u16,
    rights: u32,
    parent: (u16, u16, u32),
    add_ref: bool,
) -> isize {
    if slot >= MAX_CAPS {
        return ERR_INVAL;
    }
    if (*task_ptr(task)).caps[slot].valid {
        return ERR_BUSY;
    }
    if add_ref {
        obj_ref_inc(kind, idx);
    }
    let _ = bump_stamp(task, slot);
    let t = &mut *task_ptr(task);
    t.caps[slot] = Cap {
        kind,
        valid: true,
        idx: idx as u16,
        gen,
        rights,
        parent_task: parent.0,
        parent_slot: parent.1,
        parent_stamp: parent.2,
    };
    slot as isize
}

/// Install a capability at an explicit receiver-chosen slot and return its
/// generation-tagged handle (used by `SYS_RECV_REPLY` and direct `SYS_CALL`).
pub(crate) unsafe fn cap_alloc_at_tagged_locked(
    task: usize,
    slot: usize,
    kind: u8,
    idx: usize,
    gen: u16,
    rights: u32,
    parent: (u16, u16, u32),
    add_ref: bool,
) -> isize {
    if slot >= MAX_CAPS {
        return ERR_INVAL;
    }
    if (*task_ptr(task)).caps[slot].valid {
        return ERR_BUSY;
    }
    if add_ref {
        obj_ref_inc(kind, idx);
    }
    let stamp = bump_stamp(task, slot);
    let t = &mut *task_ptr(task);
    t.caps[slot] = Cap {
        kind,
        valid: true,
        idx: idx as u16,
        gen,
        rights,
        parent_task: parent.0,
        parent_slot: parent.1,
        parent_stamp: parent.2,
    };
    encode_handle(slot, stamp)
}

pub(crate) unsafe fn cap_remove_locked(task: usize, slot: usize) -> bool {
    if task >= MAX_TASKS || slot >= MAX_CAPS {
        return false;
    }
    let cap = {
        let t = &mut *task_ptr(task);
        if !t.caps[slot].valid {
            return false;
        }
        let c = t.caps[slot];
        t.caps[slot] = EMPTY_CAP;
        bump_stamp(task, slot);
        c
    };
    obj_ref_dec(cap.kind, cap.idx as usize);
    if cap.kind == KIND_TASK {
        let target = cap.idx as usize;
        if target < MAX_TASKS {
            let t = &*task_ptr(target);
            // An unstarted task with no remaining TCB caps can never be
            // started or joined; reclaim it instead of leaving a zombie.
            if t.state == TaskState::Created && t.refs == 1 {
                finish_task_locked(target, status_killed(), FinishKind::Killed);
            }
        }
    }
    true
}

/// Move a validated capability out of a task without dropping its object
/// reference. Used only after every `SYS_CAP_SEND*` check has passed.
pub(crate) unsafe fn cap_take_locked(task: usize, slot: usize) -> Cap {
    let t = &mut *task_ptr(task);
    let c = t.caps[slot];
    t.caps[slot] = EMPTY_CAP;
    bump_stamp(task, slot);
    c
}

/// Only live, derivable leaf capabilities may move in a message. AUTHORITY is
/// root authority and REPLY is bound to one caller, so neither is transferable.
/// Requiring a leaf keeps derivation/revocation parent links valid across moves.
pub(crate) unsafe fn cap_transferable_locked(cur: usize, slot: usize) -> bool {
    let cap = (*task_ptr(cur)).caps[slot];
    if !cap.valid || !object_alive(&cap) {
        return false;
    }
    if matches!(cap.kind, KIND_AUTHORITY | KIND_REPLY) {
        return false;
    }
    let stamp = CAP_STAMPS[cur][slot];
    for t in 0..MAX_TASKS {
        let task = &*task_ptr(t);
        if task.state == TaskState::Unused {
            continue;
        }
        for s in 0..MAX_CAPS {
            let child = task.caps[s];
            if child.valid
                && child.parent_task as usize == cur
                && child.parent_slot as usize == slot
                && child.parent_stamp == stamp
            {
                return false;
            }
        }
    }
    true
}

pub(crate) unsafe fn sys_derive(cur: usize, old_handle: usize, requested: usize) -> isize {
    let Some(old) = lookup_cap_raw(cur, old_handle) else {
        return ERR_BADF;
    };
    if !object_alive(&old) {
        return ERR_BADF;
    }
    // Rights are a 32-bit mask. Never silently discard high bits of the
    // syscall argument: a malformed request must not become a valid subset.
    if requested > u32::MAX as usize {
        return ERR_INVAL;
    }
    let req = requested as u32;
    if req == 0 || req & !allowed_rights(old.kind).unwrap_or(0) != 0 {
        return ERR_INVAL;
    }
    if req & !old.rights != 0 {
        return ERR_PERM;
    }
    let Some(old_slot) = decode_handle(cur, old_handle) else {
        return ERR_BADF;
    };
    let parent_stamp = CAP_STAMPS[cur][old_slot];
    cap_alloc_locked(
        cur,
        old.kind,
        old.idx as usize,
        old.gen,
        req,
        (cur as u16, old_slot as u16, parent_stamp),
        true,
    )
}

pub(crate) unsafe fn sys_cap_delete(cur: usize, handle: usize) -> isize {
    let Some(slot) = decode_handle(cur, handle) else {
        return ERR_BADF;
    };
    let cap = (*task_ptr(cur)).caps[slot];
    if !cap.valid {
        return ERR_BADF;
    }
    // Bootstrap root authority is immutable and cannot be deleted via syscall.
    if cur == 0 && cap.kind == KIND_AUTHORITY && cap.parent_task == NO_OBJ {
        return ERR_PERM;
    }
    if cap_remove_locked(cur, slot) {
        0
    } else {
        ERR_BADF
    }
}

pub(crate) unsafe fn sys_cap_resolve(cur: usize, raw_slot: usize) -> isize {
    if raw_slot >= MAX_CAPS {
        return ERR_BADF;
    }
    let slot = raw_slot;
    let cap = (*task_ptr(cur)).caps[slot];
    if !cap.valid || !object_alive(&cap) {
        return ERR_BADF;
    }
    let stamp = CAP_STAMPS[cur][slot];
    if stamp == 0 {
        return ERR_BADF;
    }
    encode_handle(slot, stamp)
}

const MARK_WORDS: usize = (MAX_TASKS * MAX_CAPS + 63) / 64;

fn mark_bit(mark: &mut [u64; MARK_WORDS], t: usize, s: usize) {
    mark[(t * MAX_CAPS + s) / 64] |= 1u64 << ((t * MAX_CAPS + s) % 64);
}

fn is_marked(mark: &[u64; MARK_WORDS], t: usize, s: usize) -> bool {
    mark[(t * MAX_CAPS + s) / 64] & (1u64 << ((t * MAX_CAPS + s) % 64)) != 0
}

pub(crate) unsafe fn sys_revoke(cur: usize, handle: usize) -> isize {
    let Some(root_cap) = lookup_cap_raw(cur, handle) else {
        return ERR_BADF;
    };
    if !object_alive(&root_cap) {
        return ERR_BADF;
    }
    let Some(root_slot) = decode_handle(cur, handle) else {
        return ERR_BADF;
    };
    let mut marked = [0u64; MARK_WORDS];
    mark_bit(&mut marked, cur, root_slot);
    loop {
        let mut changed = false;
        for t in 0..MAX_TASKS {
            for s in 0..MAX_CAPS {
                if is_marked(&marked, t, s) {
                    continue;
                }
                let cap = (*task_ptr(t)).caps[s];
                if !cap.valid || cap.parent_task == NO_OBJ {
                    continue;
                }
                let pt = cap.parent_task as usize;
                let ps = cap.parent_slot as usize;
                if pt < MAX_TASKS
                    && ps < MAX_CAPS
                    && is_marked(&marked, pt, ps)
                    && CAP_STAMPS[pt][ps] == cap.parent_stamp
                {
                    mark_bit(&mut marked, t, s);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    for t in 0..MAX_TASKS {
        for s in 0..MAX_CAPS {
            if is_marked(&marked, t, s) && !(t == cur && s == root_slot) {
                cap_remove_locked(t, s);
            }
        }
    }
    0
}

pub(crate) unsafe fn sys_cap_grant(
    cur: usize,
    tcb_handle: usize,
    dest_slot: usize,
    src_handle: usize,
    requested: usize,
) -> isize {
    let tcap = match lookup_rights(
        cur,
        tcb_handle,
        KIND_TASK,
        (RIGHT_TCTL | RIGHT_GRANT) as u32,
    ) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(src) = lookup_cap_raw(cur, src_handle) else {
        return ERR_BADF;
    };
    if !object_alive(&src) {
        return ERR_BADF;
    }
    if dest_slot >= MAX_CAPS {
        return ERR_INVAL;
    }
    if requested > u32::MAX as usize {
        return ERR_INVAL;
    }
    let req = requested as u32;
    if req == 0 || req & !allowed_rights(src.kind).unwrap_or(0) != 0 {
        return ERR_INVAL;
    }
    if req & !src.rights != 0 {
        return ERR_PERM;
    }
    let target = tcap.idx as usize;
    {
        let t = &*task_ptr(target);
        if t.state == TaskState::Unused || t.state == TaskState::Dead {
            return ERR_INVAL;
        }
        if t.caps[dest_slot].valid {
            return ERR_BUSY;
        }
    }
    let Some(src_slot) = decode_handle(cur, src_handle) else {
        return ERR_BADF;
    };
    let parent_stamp = CAP_STAMPS[cur][src_slot];
    cap_alloc_at_locked(
        target,
        dest_slot,
        src.kind,
        src.idx as usize,
        src.gen,
        req,
        (cur as u16, src_slot as u16, parent_stamp),
        true,
    )
}
