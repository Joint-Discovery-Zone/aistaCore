//! Capability tables, rights checks, derivation, grants and revocation.
use super::*;

pub(crate) static mut CAP_STAMPS: [[u32; MAX_CAPS]; MAX_TASKS] = [[0; MAX_CAPS]; MAX_TASKS];

pub(crate) fn bump_stamp(t: usize, s: usize) -> u32 {
    unsafe {
        let n = CAP_STAMPS[t][s].wrapping_add(1);
        let n = if n == 0 { 1 } else { n };
        CAP_STAMPS[t][s] = n;
        n
    }
}

pub(crate) fn object_alive(cap: &Cap) -> bool {
    unsafe {
        match cap.kind {
            KIND_AUTHORITY => cap.idx == 0 && cap.gen == AUTHORITY_GEN,
            KIND_ENDPOINT => {
                let i = cap.idx as usize;
                i < MAX_ENDPOINTS && (*endpoint_ptr(i)).used && (*endpoint_ptr(i)).gen == cap.gen
            }
            KIND_NOTIFICATION => {
                let i = cap.idx as usize;
                i < MAX_NOTIFICATIONS
                    && (*notification_ptr(i)).used
                    && (*notification_ptr(i)).gen == cap.gen
            }
            KIND_AS => {
                let i = cap.idx as usize;
                i < MAX_AS && (*as_ptr(i)).used && (*as_ptr(i)).gen == cap.gen
            }
            KIND_TASK => {
                let i = cap.idx as usize;
                i < MAX_TASKS
                    && (*task_ptr(i)).state != TaskState::Unused
                    && (*task_ptr(i)).gen == cap.gen
            }
            KIND_FRAME => {
                let i = cap.idx as usize;
                i < ARENA_PAGES && PAGE_USED[i] && PAGE_IS_FRAME[i] && PAGE_GEN[i] == cap.gen
            }
            _ => false,
        }
    }
}

pub(crate) unsafe fn lookup_cap_raw(cur: usize, handle: usize) -> Option<Cap> {
    if handle >= MAX_CAPS {
        return None;
    }
    let cap = (*task_ptr(cur)).caps[handle];
    if cap.valid { Some(cap) } else { None }
}

pub(crate) unsafe fn lookup_rights(cur: usize, handle: usize, kind: u8, required: u32) -> Result<Cap, isize> {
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
        KIND_AUTHORITY => return None,
        KIND_ENDPOINT => (RIGHT_SEND | RIGHT_RECV) as u32,
        KIND_NOTIFICATION => (RIGHT_NOTIFY | RIGHT_WAIT) as u32,
        KIND_AS => (RIGHT_MAP | RIGHT_UNMAP | RIGHT_PROTECT) as u32,
        KIND_TASK => (RIGHT_TCTL | RIGHT_GRANT) as u32,
        KIND_FRAME => (PROT_READ | PROT_WRITE | PROT_EXEC) as u32,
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
    if add_ref && !obj_ref_inc(kind, idx) {
        return ERR_NOMEM;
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
    let _ = stamp;
    slot as isize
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
        if c.kind == KIND_AUTHORITY {
            return false; // root authority is not removable
        }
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

pub(crate) unsafe fn sys_endpoint(cur: usize, auth_handle: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_IPC as u32) {
        return e;
    }
    let ep = match alloc_endpoint_object() {
        Ok(v) => v as usize,
        Err(e) => return e,
    };
    let slot = cap_alloc_locked(
        cur,
        KIND_ENDPOINT,
        ep,
        (*endpoint_ptr(ep)).gen,
        (RIGHT_SEND | RIGHT_RECV) as u32,
        NO_PARENT,
        false,
    );
    if slot < 0 {
        obj_ref_dec(KIND_ENDPOINT, ep);
    }
    slot
}

pub(crate) unsafe fn sys_derive(cur: usize, old_handle: usize, requested: usize) -> isize {
    let Some(old) = lookup_cap_raw(cur, old_handle) else {
        return ERR_BADF;
    };
    if !object_alive(&old) {
        return ERR_BADF;
    }
    if old.kind == KIND_AUTHORITY {
        return ERR_PERM; // root authority is unique and non-delegable
    }
    let req = requested as u32;
    if req == 0 || req & !allowed_rights(old.kind).unwrap_or(0) != 0 {
        return ERR_INVAL;
    }
    if req & !old.rights != 0 {
        return ERR_PERM;
    }
    let parent_stamp = CAP_STAMPS[cur][old_handle];
    cap_alloc_locked(
        cur,
        old.kind,
        old.idx as usize,
        old.gen,
        req,
        (cur as u16, old_handle as u16, parent_stamp),
        true,
    )
}

pub(crate) unsafe fn sys_cap_delete(cur: usize, handle: usize) -> isize {
    if handle >= MAX_CAPS {
        return ERR_BADF;
    }
    if cap_remove_locked(cur, handle) { 0 } else { ERR_BADF }
}

const MARK_WORDS: usize = (MAX_TASKS * MAX_CAPS + 63) / 64;

pub(crate) fn mark_bit(mark: &mut [u64; MARK_WORDS], t: usize, s: usize) {
    mark[(t * MAX_CAPS + s) / 64] |= 1u64 << ((t * MAX_CAPS + s) % 64);
}
pub(crate) fn is_marked(mark: &[u64; MARK_WORDS], t: usize, s: usize) -> bool {
    mark[(t * MAX_CAPS + s) / 64] & (1u64 << ((t * MAX_CAPS + s) % 64)) != 0
}

pub(crate) unsafe fn sys_revoke(cur: usize, handle: usize) -> isize {
    let Some(root_cap) = lookup_cap_raw(cur, handle) else {
        return ERR_BADF;
    };
    if !object_alive(&root_cap) {
        return ERR_BADF;
    }
    let mut marked = [0u64; MARK_WORDS];
    mark_bit(&mut marked, cur, handle);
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
            if is_marked(&marked, t, s) && !(t == cur && s == handle) {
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
    if src.kind == KIND_AUTHORITY {
        return ERR_PERM; // root authority is unique and non-delegable
    }
    if dest_slot >= MAX_CAPS {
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
    let parent_stamp = CAP_STAMPS[cur][src_handle];
    cap_alloc_locked(
        target,
        src.kind,
        src.idx as usize,
        src.gen,
        req,
        (cur as u16, src_handle as u16, parent_stamp),
        true,
    )
}
