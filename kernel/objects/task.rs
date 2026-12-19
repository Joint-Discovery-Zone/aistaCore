//! Task table, wait queues, lifecycle and task syscalls.
use super::*;
use core::ptr::addr_of_mut;

pub(crate) static mut TASKS: [Task; MAX_TASKS] = [EMPTY_TASK; MAX_TASKS];
pub(crate) static mut STATS_EXITED: usize = 0;
pub(crate) static mut STATS_FAULTED: usize = 0;
pub(crate) static mut STATS_KILLED: usize = 0;
pub(crate) static mut STATS_BAD: usize = 0;

pub unsafe fn task_ptr(idx: usize) -> *mut Task {
    (addr_of_mut!(TASKS) as *mut Task).add(idx)
}

/// Root page table of a live task's private address space.
pub unsafe fn task_root(idx: usize) -> Option<usize> {
    let ai = (*task_ptr(idx)).as_idx;
    if ai == NO_OBJ {
        return None;
    }
    let a = &*as_ptr(ai as usize);
    if a.used { Some(a.root) } else { None }
}

// ---------------------------------------------------------------------------
// Intrusive per-object wait queues (a task waits on at most one object).
// ---------------------------------------------------------------------------

pub(crate) unsafe fn wq_push(q: *mut WaitQueue, task: usize) {
    let t = &mut *task_ptr(task);
    t.wait_next = NO_OBJ;
    t.wait_prev = (*q).tail;
    if (*q).tail == NO_OBJ {
        (*q).head = task as u16;
    } else {
        let tail = &mut *task_ptr((*q).tail as usize);
        tail.wait_next = task as u16;
    }
    (*q).tail = task as u16;
}

pub(crate) unsafe fn wq_pop(q: *mut WaitQueue) -> Option<usize> {
    let head = (*q).head;
    if head == NO_OBJ {
        return None;
    }
    let next = (*task_ptr(head as usize)).wait_next;
    (*q).head = next;
    if next == NO_OBJ {
        (*q).tail = NO_OBJ;
    } else {
        (*task_ptr(next as usize)).wait_prev = NO_OBJ;
    }
    let t = &mut *task_ptr(head as usize);
    t.wait_next = NO_OBJ;
    t.wait_prev = NO_OBJ;
    Some(head as usize)
}

pub(crate) unsafe fn wq_remove(q: *mut WaitQueue, task: usize) {
    let t = &mut *task_ptr(task);
    let prev = t.wait_prev;
    let next = t.wait_next;
    if (*q).head != task as u16 && prev == NO_OBJ {
        return; // not linked
    }
    if prev == NO_OBJ {
        (*q).head = next;
    } else {
        (*task_ptr(prev as usize)).wait_next = next;
    }
    if next == NO_OBJ {
        (*q).tail = prev;
    } else {
        (*task_ptr(next as usize)).wait_prev = prev;
    }
    t.wait_next = NO_OBJ;
    t.wait_prev = NO_OBJ;
}

// ---------------------------------------------------------------------------
// Task finalization: remove waits, wake joiners, drop caps, release memory.
// ---------------------------------------------------------------------------

pub unsafe fn finish_task_locked(idx: usize, status: u64, kind: FinishKind) {
    if idx >= MAX_TASKS {
        return;
    }
    let state = (*task_ptr(idx)).state;
    if state == TaskState::Unused || state == TaskState::Dead {
        return;
    }
    match state {
        TaskState::BlockedSend { ep } => {
            let e = ep as usize;
            wq_remove(addr_of_mut!((*endpoint_ptr(e)).send_q), idx);
            obj_ref_dec(KIND_ENDPOINT, e);
        }
        TaskState::BlockedRecv { ep, .. } => {
            let e = ep as usize;
            wq_remove(addr_of_mut!((*endpoint_ptr(e)).recv_q), idx);
            obj_ref_dec(KIND_ENDPOINT, e);
        }
        TaskState::BlockedNotify { notif, .. } => {
            let n = notif as usize;
            wq_remove(addr_of_mut!((*notification_ptr(n)).wait_q), idx);
            obj_ref_dec(KIND_NOTIFICATION, n);
        }
        _ => {}
    }

    {
        let t = &mut *task_ptr(idx);
        t.state = TaskState::Dead;
        t.exit_status = status;
        t.kill_pending = false;
        t.wait_next = NO_OBJ;
        t.wait_prev = NO_OBJ;
    }

    // Wake every task blocked in SYS_TASK_WAIT on this TCB.
    for w in 0..MAX_TASKS {
        let (tcb, ptr) = match (*task_ptr(w)).state {
            TaskState::BlockedWait { tcb, ptr } => (tcb as usize, ptr),
            _ => continue,
        };
        if tcb != idx {
            continue;
        }
        let data = status.to_ne_bytes();
        let ok = task_root(w)
            .map(|r| copy_to_user(r, ptr, &data).is_ok())
            .unwrap_or(false);
        if ok {
            let t = &mut *task_ptr(w);
            t.state = TaskState::Ready;
            t.frame.regs[10] = 0;
        } else {
            let t = &mut *task_ptr(w);
            t.state = TaskState::Running; // transient unowned task for fault cleanup
            finish_task_locked(w, status_fault(ERR_FAULT as usize), FinishKind::Faulted);
        }
    }

    // Revoke every capability owned by the dying task.
    for s in 0..MAX_CAPS {
        if (*task_ptr(idx)).caps[s].valid {
            cap_remove_locked(idx, s);
        }
    }

    // Drop the TCB's private reference on its address space. Waiters cannot
    // run concurrently, and no other hart can be using a Dead/Created TCB.
    let as_idx = (*task_ptr(idx)).as_idx;
    if as_idx != NO_OBJ {
        (*task_ptr(idx)).as_idx = NO_OBJ;
        let a = &mut *as_ptr(as_idx as usize);
        a.owner = NO_OBJ;
        obj_ref_dec(KIND_AS, as_idx as usize);
    }

    match kind {
        FinishKind::Exited => {
            STATS_EXITED += 1;
            // A child task's exit code is ordinary task status, not a kernel
            // failure; only the bootstrap task's exit status gates shutdown.
            if idx == 0 && status & 0xffff_ffff != 0 {
                STATS_BAD += 1;
            }
        }
        FinishKind::Faulted => STATS_FAULTED += 1,
        FinishKind::Killed => STATS_KILLED += 1,
    }

    // Release the scheduler reference. If the parent still holds a TCB cap,
    // the Dead TCB remains as a zombie until the parent deletes that cap.
    obj_ref_dec(KIND_TASK, idx);
}

/// Bootstrap TCB (slot 0) with the full-authority root capability at slot 0.
pub unsafe fn install_bootstrap_task(as_idx: usize, entry: usize, sp: usize) -> Option<usize> {
    {
        let a = &mut *as_ptr(as_idx);
        if a.owner != NO_OBJ {
            return None;
        }
        a.owner = 0;
    }
    let t = &mut *task_ptr(0);
    let gen = next_gen16(t.gen);
    *t = EMPTY_TASK;
    t.gen = gen;
    t.refs = 1;
    t.state = TaskState::Running;
    t.as_idx = as_idx as u16;
    t.frame.sstatus = 1 << 5; // SPIE=1: U-mode runs with interrupts enabled
    t.frame.sepc = entry;
    t.frame.regs[2] = sp;
    let slot = cap_alloc_locked(
        0,
        KIND_AUTHORITY,
        0,
        AUTHORITY_GEN,
        RIGHT_AUTH_ALL as u32,
        NO_PARENT,
        false,
    );
    if slot != 0 {
        // Slot 0 is always free in the freshly initialized TCB.
        return None;
    }
    Some(0)
}

pub(crate) unsafe fn sys_exit(cur: usize, code: usize) -> isize {
    // The memory-reclaim stress test creates hundreds of zero-exit tasks;
    // only log non-zero exits and init's final clean exit.
    if code != 0 || cur == 0 {
        let mut line = LogLine::new();
        line.push(b"aista: exit task=")
            .push_dec(cur as u64)
            .push(b" code=")
            .push_dec(code as u64)
            .push(b"\n");
        line.emit();
    }
    // Switch away before finish_task_locked may destroy this address space.
    switch_address_space(kernel_root());
    finish_task_locked(cur, status_exit(code), FinishKind::Exited);
    0
}

pub(crate) unsafe fn sys_yield(cur: usize) -> isize {
    let t = &mut *task_ptr(cur);
    if t.state == TaskState::Running {
        t.state = TaskState::Ready;
    }
    0
}

pub(crate) unsafe fn sys_task_create(
    cur: usize,
    auth_handle: usize,
    as_handle: usize,
    entry: usize,
    sp: usize,
    arg: usize,
) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_TASK as u32) {
        return e;
    }
    let as_cap = match lookup_rights(cur, as_handle, KIND_AS, RIGHT_MAP as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let as_idx = as_cap.idx as usize;
    {
        let a = &*as_ptr(as_idx);
        if a.owner != NO_OBJ {
            return ERR_BUSY;
        }
        if translate_user_exec(a.root, entry).is_none() {
            return ERR_INVAL;
        }
        if sp & 0xf != 0 || sp < 8 || translate_user(a.root, sp - 8, true).is_none() {
            return ERR_INVAL;
        }
    }
    let mut free_slot = None;
    for i in 0..MAX_TASKS {
        if (*task_ptr(i)).state == TaskState::Unused {
            free_slot = Some(i);
            break;
        }
    }
    let Some(slot) = free_slot else { return ERR_NOMEM };
    // Ensure the caller has a free cap slot before attaching the AS.
    {
        let t = &*task_ptr(cur);
        if !(0..MAX_CAPS).any(|s| !t.caps[s].valid) {
            return ERR_NOMEM;
        }
    }
    let t = &mut *task_ptr(slot);
    let gen = next_gen16(t.gen);
    *t = EMPTY_TASK;
    t.gen = gen;
    t.refs = 1; // scheduler reference
    t.state = TaskState::Created;
    t.as_idx = as_idx as u16;
    t.frame.sstatus = 1 << 5;
    t.frame.sepc = entry;
    t.frame.regs[2] = sp;
    t.frame.regs[10] = arg;
    (*as_ptr(as_idx)).owner = slot as u16;
    let _ = obj_ref_inc(KIND_AS, as_idx);
    let handle = cap_alloc_locked(
        cur,
        KIND_TASK,
        slot,
        gen,
        (RIGHT_TCTL | RIGHT_GRANT) as u32,
        NO_PARENT,
        true,
    );
    if handle < 0 {
        let t = &mut *task_ptr(slot);
        t.state = TaskState::Unused;
        t.refs = 0;
        t.as_idx = NO_OBJ;
        (*as_ptr(as_idx)).owner = NO_OBJ;
        obj_ref_dec(KIND_AS, as_idx);
        return ERR_NOMEM;
    }
    handle
}

pub(crate) unsafe fn sys_task_start(cur: usize, handle: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_TASK, RIGHT_TCTL as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let t = &mut *task_ptr(cap.idx as usize);
    match t.state {
        TaskState::Created => {
            t.state = TaskState::Ready;
            0
        }
        TaskState::Unused => ERR_BADF,
        _ => ERR_BUSY,
    }
}

pub(crate) unsafe fn sys_task_wait(cur: usize, handle: usize, ptr: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_TASK, RIGHT_TCTL as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let target = cap.idx as usize;
    if target == cur {
        return ERR_INVAL;
    }
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    if !user_range_ok(root, ptr, 8, true) {
        return ERR_FAULT;
    }
    let (state, status) = {
        let t = &*task_ptr(target);
        (t.state, t.exit_status)
    };
    if state == TaskState::Dead {
        let data = status.to_ne_bytes();
        return if copy_to_user(root, ptr, &data).is_ok() { 0 } else { ERR_FAULT };
    }
    let t = &mut *task_ptr(cur);
    t.state = TaskState::BlockedWait { tcb: target as u16, ptr };
    0
}

pub(crate) unsafe fn sys_task_kill(cur: usize, handle: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_TASK, RIGHT_TCTL as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let target = cap.idx as usize;
    if target == cur {
        return ERR_INVAL;
    }
    let state = (*task_ptr(target)).state;
    match state {
        TaskState::Unused => ERR_BADF,
        TaskState::Dead => 0,
        TaskState::Running => {
            (*task_ptr(target)).kill_pending = true;
            for h in 0..crate::MAX_HARTS {
                if crate::HART_CURRENT[h] == target {
                    crate::send_ipi(h);
                    break;
                }
            }
            0
        }
        _ => {
            let mut line = LogLine::new();
            line.push(b"aista: kill task=").push_dec(target as u64).push(b"\n");
            line.emit();
            finish_task_locked(target, status_killed(), FinishKind::Killed);
            0
        }
    }
}
