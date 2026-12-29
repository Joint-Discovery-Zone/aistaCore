//! Synchronous IPC endpoints, one-shot Call/Reply RPC, atomic capability
//! transfer, and concurrent read-side fastpaths with direct IPC handoff.

use super::*;
use crate::memory::*;
use aista_abi::*;
use core::ptr::addr_of_mut;
use core::sync::atomic::Ordering;

/// Lock-free Reply slot allocation via `REPLY_USED_MASK`, safe under either
/// `KERNEL_RW.read_lock` or `KERNEL_RW.write_lock`.
pub(crate) unsafe fn alloc_reply_atomic(cur: usize, ptr: usize, hart: usize) -> Option<usize> {
    loop {
        let mask = REPLY_USED_MASK.load(Ordering::Acquire);
        let free = (!mask).trailing_zeros() as usize;
        if free >= MAX_REPLIES {
            return None;
        }
        let bit = 1u64 << free;
        if REPLY_USED_MASK
            .compare_exchange_weak(mask, mask | bit, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            REPLY_LOCKS[free].acquire(hart);
            let r = &mut *reply_ptr(free);
            r.used = true;
            r.gen = next_gen16(r.gen);
            r.refs = 1; // owned by the pending call message
            r.replied = false;
            r.cancelled = false;
            r.caller = cur as u16;
            r.caller_ptr = ptr;
            REPLY_LOCKS[free].release();
            return Some(free);
        }
    }
}

/// Finalize a Reply object (called under exclusive `KERNEL_RW.write_lock`).
pub(crate) unsafe fn reply_finalize(idx: usize) {
    let r = &mut *reply_ptr(idx);
    let caller = r.caller;
    let wake_error = !r.replied && !r.cancelled && caller != NO_OBJ;
    r.used = false;
    r.refs = 0;
    r.replied = false;
    r.cancelled = false;
    r.caller = NO_OBJ;
    r.caller_ptr = 0;
    REPLY_USED_MASK.fetch_and(!(1u64 << idx), Ordering::Release);
    if wake_error && (caller as usize) < MAX_TASKS {
        let c = caller as usize;
        if let TaskState::BlockedReply { reply, .. } = (*task_ptr(c)).state {
            if reply as usize == idx && !(*task_ptr(c)).kill_pending {
                (*task_ptr(c)).frame.regs[10] = ERR_NOENT as usize;
                crate::sched_mark_ready(c, crate::arch::current_hart());
            }
        }
    }
}

pub(crate) unsafe fn release_message_locked(msg: &Message) {
    for i in 0..(msg.caps_count as usize).min(MAX_MSG_CAPS) {
        let c = msg.caps[i];
        obj_ref_dec(c.kind, c.idx as usize);
    }
    if msg.reply != NO_OBJ {
        obj_ref_dec(KIND_REPLY, msg.reply as usize);
    }
}

pub(crate) unsafe fn ep_push_back(ep: usize, msg: Message) {
    let e = &mut *endpoint_ptr(ep);
    if (e.count as usize) >= MSG_DEPTH {
        panic!("endpoint buffer overflow");
    }
    e.msgs[e.count as usize] = msg;
    e.count += 1;
}

pub(crate) unsafe fn ep_pop_front(ep: usize) -> Message {
    let e = &mut *endpoint_ptr(ep);
    if e.count == 0 {
        panic!("endpoint underflow");
    }
    let msg = e.msgs[0];
    for i in 1..(e.count as usize) {
        e.msgs[i - 1] = e.msgs[i];
    }
    e.count -= 1;
    msg
}

/// Promote one blocked sender after a dequeue. Safe under either `write_lock`
/// or `read_lock + EP_LOCKS[ep]` (caller holds a live cap, so `ep.refs > 1`).
pub(crate) unsafe fn promote_sender_locked(ep: usize, hart: usize) {
    let sender = wq_pop(addr_of_mut!((*endpoint_ptr(ep)).send_q));
    let Some(s) = sender else {
        return;
    };
    let msg = (*task_ptr(s)).wait_msg;
    ep_push_back(ep, msg);
    (*task_ptr(s)).frame.regs[10] = 0;
    crate::sched_mark_ready(s, hart);
    // Decrement the wait reference without destroying the endpoint (caller
    // holds a live endpoint capability, so refs remains >= 1).
    let e = &mut *endpoint_ptr(ep);
    if e.refs <= 1 {
        panic!("promote_sender: ep refs underflow");
    }
    e.refs -= 1;
}

pub(crate) unsafe fn alloc_endpoint_object_backed(slab_ppn: u16) -> Result<usize, isize> {
    let mut free = None;
    for i in 0..MAX_ENDPOINTS {
        if !(*endpoint_ptr(i)).used {
            free = Some(i);
            break;
        }
    }
    let Some(ep) = free else {
        return Err(ERR_NOMEM);
    };
    let e = &mut *endpoint_ptr(ep);
    e.used = true;
    e.gen = next_gen16(e.gen);
    e.refs = 1;
    e.count = 0;
    e.msgs = [EMPTY_MSG; MSG_DEPTH];
    e.send_q = EMPTY_WAIT_QUEUE;
    e.recv_q = EMPTY_WAIT_QUEUE;
    e.slab_ppn = slab_ppn;
    Ok(ep)
}

unsafe fn alloc_endpoint_object() -> Result<usize, isize> {
    alloc_endpoint_object_backed(NO_OBJ)
}

// ---------------------------------------------------------------------------
// Concurrent read-side IPC fastpaths (hold KERNEL_RW.read_lock + per-object lock).
// ---------------------------------------------------------------------------

/// Concurrent `SYS_CALL` with direct IPC handoff when a receiver is already
/// blocked in `SYS_RECV_REPLY` on the target endpoint.
pub(crate) unsafe fn fast_sys_call(
    cur: usize,
    hart: usize,
    handle: usize,
    send_ptr: usize,
    recv_ptr: usize,
) -> FastResult {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_SEND as u32) {
        Ok(c) => c,
        Err(e) => return FastResult::Return(e),
    };
    let Some(root) = task_root(cur) else {
        return FastResult::Return(ERR_FAULT);
    };
    if !user_range_ok(root, recv_ptr, MESSAGE_SIZE, true) {
        return FastResult::Return(ERR_FAULT);
    }
    #[cfg(aista_fault_suite)]
    if take_injected_fault(6) {
        return FastResult::Return(ERR_FAULT);
    }
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, send_ptr, &mut msg.bytes).is_err() {
        return FastResult::Return(ERR_FAULT);
    }
    let ep = cap.idx as usize;
    EP_LOCKS[ep].acquire(hart);
    if ((*endpoint_ptr(ep)).count as usize) >= MSG_DEPTH {
        EP_LOCKS[ep].release();
        return FastResult::Return(ERR_AGAIN);
    }

    // Check if head of recv_q is blocked in SYS_RECV_REPLY.
    let head = (*endpoint_ptr(ep)).recv_q.head;
    if head != NO_OBJ {
        let rr = head as usize;
        let reserved = (*task_ptr(rr)).recv_reply_slot;
        if reserved != NO_OBJ {
            let recv_dst = match (*task_ptr(rr)).state {
                TaskState::BlockedRecv { ptr, .. } => ptr,
                _ => panic!("recv queue holds wrong state"),
            };
            // Pre-validate receiver buffer and destination cap slot before
            // mutating any state. If the peer would fault, fall back to
            // write_lock slowpath for clean fault cleanup.
            let peer_ok = (reserved as usize) < MAX_CAPS
                && !(*task_ptr(rr)).caps[reserved as usize].valid
                && task_root(rr)
                    .map(|r| user_range_ok(r, recv_dst, MESSAGE_SIZE, true))
                    .unwrap_or(false);
            if !peer_ok {
                EP_LOCKS[ep].release();
                return FastResult::Fallback;
            }
            let Some(ridx) = alloc_reply_atomic(cur, recv_ptr, hart) else {
                EP_LOCKS[ep].release();
                return FastResult::Return(ERR_NOMEM);
            };
            let rgen = (*reply_ptr(ridx)).gen;
            wq_pop(addr_of_mut!((*endpoint_ptr(ep)).recv_q));
            // Copy request directly to receiver's verified buffer.
            let rr_root = task_root(rr).unwrap();
            let _ = copy_to_user(rr_root, recv_dst, &msg.bytes);
            // Move the message's 1 Reply ref directly into receiver's cap slot.
            let installed = cap_alloc_at_tagged_locked(
                rr,
                reserved as usize,
                KIND_REPLY,
                ridx,
                rgen,
                0,
                NO_PARENT,
                false,
            );
            // Drop receiver's wait reference (caller still holds an ep cap).
            (*endpoint_ptr(ep)).refs -= 1;

            // Update caller -> BlockedReply and receiver -> ready/running.
            {
                let ct = &mut *task_ptr(cur);
                ct.frame.sepc = ct.frame.sepc.wrapping_add(4);
                ct.state = TaskState::BlockedReply {
                    reply: ridx as u16,
                    ptr: recv_ptr,
                };
            }
            {
                let rt = &mut *task_ptr(rr);
                rt.recv_reply_slot = NO_OBJ;
                rt.frame.regs[10] = installed as usize;
            }
            // Direct same-hart IPC handoff avoids runqueue contention and
            // cross-hart bouncing when receiver may run on this hart.
            // Update scheduler state BEFORE releasing EP_LOCKS[ep] so no remote
            // hart can wake `cur` or race with `rr` before `cur` parks.
            if crate::sched_can_handoff(hart, rr) {
                crate::sched_handoff_to(hart, cur, rr);
                EP_LOCKS[ep].release();
                return FastResult::Handoff(rr);
            }
            crate::sched_park_current(hart, cur);
            EP_LOCKS[ep].release();
            crate::sched_mark_ready(rr, hart);
            return FastResult::Reschedule;
        }
    }

    // Buffered call: no receiver currently waiting in RECV_REPLY.
    let Some(ridx) = alloc_reply_atomic(cur, recv_ptr, hart) else {
        EP_LOCKS[ep].release();
        return FastResult::Return(ERR_NOMEM);
    };
    msg.reply = ridx as u16;
    {
        let ct = &mut *task_ptr(cur);
        ct.frame.sepc = ct.frame.sepc.wrapping_add(4);
        ct.state = TaskState::BlockedReply {
            reply: ridx as u16,
            ptr: recv_ptr,
        };
    }
    ep_push_back(ep, msg);
    crate::sched_park_current(hart, cur);
    EP_LOCKS[ep].release();
    FastResult::Reschedule
}

/// Concurrent `SYS_RECV_REPLY` under `read_lock + EP_LOCKS[ep]`.
pub(crate) unsafe fn fast_sys_recv_reply(
    cur: usize,
    hart: usize,
    handle: usize,
    ptr: usize,
    slot: usize,
) -> FastResult {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_RECV as u32) {
        Ok(c) => c,
        Err(e) => return FastResult::Return(e),
    };
    if slot >= MAX_CAPS {
        return FastResult::Return(ERR_INVAL);
    }
    let Some(root) = task_root(cur) else {
        return FastResult::Return(ERR_FAULT);
    };
    if !user_range_ok(root, ptr, MESSAGE_SIZE, true) {
        return FastResult::Return(ERR_FAULT);
    }
    if (*task_ptr(cur)).caps[slot].valid {
        return FastResult::Return(ERR_BUSY);
    }
    let ep = cap.idx as usize;
    EP_LOCKS[ep].acquire(hart);
    if (*endpoint_ptr(ep)).count > 0 {
        let msg = (*endpoint_ptr(ep)).msgs[0];
        if msg.caps_count != 0 {
            EP_LOCKS[ep].release();
            return FastResult::Return(ERR_INVAL);
        }
        #[cfg(aista_fault_suite)]
        if take_injected_fault(1) {
            EP_LOCKS[ep].release();
            return FastResult::Return(ERR_FAULT);
        }
        if copy_to_user(root, ptr, &msg.bytes).is_err() {
            EP_LOCKS[ep].release();
            return FastResult::Return(ERR_FAULT);
        }
        if msg.reply != NO_OBJ {
            let ridx = msg.reply as usize;
            let gen = (*reply_ptr(ridx)).gen;
            // Transfer the queued message's 1 Reply ref directly to `slot`.
            let installed = cap_alloc_at_tagged_locked(
                cur,
                slot,
                KIND_REPLY,
                ridx,
                gen,
                0,
                NO_PARENT,
                false,
            );
            if installed < 0 {
                EP_LOCKS[ep].release();
                return FastResult::Return(installed);
            }
            ep_pop_front(ep);
            promote_sender_locked(ep, hart);
            EP_LOCKS[ep].release();
            return FastResult::Return(installed);
        }
        ep_pop_front(ep);
        promote_sender_locked(ep, hart);
        EP_LOCKS[ep].release();
        return FastResult::Return(0);
    }
    {
        let t = &mut *task_ptr(cur);
        t.frame.sepc = t.frame.sepc.wrapping_add(4);
        t.state = TaskState::BlockedRecv { ep: ep as u16, ptr };
        t.recv_reply_slot = slot as u16;
    }
    wq_push(addr_of_mut!((*endpoint_ptr(ep)).recv_q), cur);
    (*endpoint_ptr(ep)).refs += 1;
    crate::sched_park_current(hart, cur);
    EP_LOCKS[ep].release();
    FastResult::Reschedule
}

/// Concurrent `SYS_REPLY` under `read_lock + REPLY_LOCKS[ridx]`.
pub(crate) unsafe fn fast_sys_reply(
    cur: usize,
    hart: usize,
    handle: usize,
    ptr: usize,
) -> FastResult {
    let cap = match lookup_rights(cur, handle, KIND_REPLY, 0) {
        Ok(c) => c,
        Err(e) => return FastResult::Return(e),
    };
    let Some(reply_slot) = decode_handle(cur, handle) else {
        return FastResult::Return(ERR_BADF);
    };
    let Some(root) = task_root(cur) else {
        return FastResult::Return(ERR_FAULT);
    };
    #[cfg(aista_fault_suite)]
    if take_injected_fault(3) {
        return FastResult::Return(ERR_FAULT);
    }
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, ptr, &mut msg.bytes).is_err() {
        return FastResult::Return(ERR_FAULT);
    }
    let ridx = cap.idx as usize;
    REPLY_LOCKS[ridx].acquire(hart);
    let r = &mut *reply_ptr(ridx);
    if !r.used || r.gen != cap.gen || r.replied || r.cancelled || r.caller == NO_OBJ {
        REPLY_LOCKS[ridx].release();
        return FastResult::Fallback;
    }
    let c = r.caller as usize;
    let cptr = r.caller_ptr;
    if c >= MAX_TASKS {
        REPLY_LOCKS[ridx].release();
        return FastResult::Fallback;
    }
    let still_waiting = match (*task_ptr(c)).state {
        TaskState::BlockedReply { reply, .. } => reply as usize == ridx,
        _ => false,
    };
    if !still_waiting {
        REPLY_LOCKS[ridx].release();
        return FastResult::Fallback;
    }
    let Some(c_root) = task_root(c) else {
        REPLY_LOCKS[ridx].release();
        return FastResult::Fallback;
    };
    if !user_range_ok(c_root, cptr, MESSAGE_SIZE, true) {
        REPLY_LOCKS[ridx].release();
        return FastResult::Fallback;
    }
    let _ = copy_to_user(c_root, cptr, &msg.bytes);

    // Commit one-shot reply, consume server capability, and release Reply slot.
    r.replied = true;
    r.caller = NO_OBJ;
    r.caller_ptr = 0;
    {
        let t = &mut *task_ptr(cur);
        t.caps[reply_slot] = EMPTY_CAP;
        bump_stamp(cur, reply_slot);
    }
    r.refs -= 1;
    let free_now = r.refs == 0;
    if free_now {
        r.used = false;
        r.replied = false;
        r.cancelled = false;
    }
    REPLY_LOCKS[ridx].release();
    if free_now {
        REPLY_USED_MASK.fetch_and(!(1u64 << ridx), Ordering::Release);
    }

    (*task_ptr(c)).frame.regs[10] = 0;
    crate::sched_mark_ready(c, hart);
    FastResult::Return(0)
}

/// Concurrent `SYS_SEND` under `read_lock + EP_LOCKS[ep]`.
pub(crate) unsafe fn fast_sys_send(
    cur: usize,
    hart: usize,
    handle: usize,
    ptr: usize,
) -> FastResult {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_SEND as u32) {
        Ok(c) => c,
        Err(e) => return FastResult::Return(e),
    };
    let Some(root) = task_root(cur) else {
        return FastResult::Return(ERR_FAULT);
    };
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, ptr, &mut msg.bytes).is_err() {
        return FastResult::Return(ERR_FAULT);
    }
    let ep = cap.idx as usize;
    EP_LOCKS[ep].acquire(hart);
    let head = (*endpoint_ptr(ep)).recv_q.head;
    if head != NO_OBJ {
        let r = head as usize;
        let recv_ptr = match (*task_ptr(r)).state {
            TaskState::BlockedRecv { ptr, .. } => ptr,
            _ => panic!("recv queue holds wrong state"),
        };
        let ok = task_root(r)
            .map(|rr| user_range_ok(rr, recv_ptr, MESSAGE_SIZE, true))
            .unwrap_or(false);
        if !ok {
            EP_LOCKS[ep].release();
            return FastResult::Fallback;
        }
        wq_pop(addr_of_mut!((*endpoint_ptr(ep)).recv_q));
        let rr_root = task_root(r).unwrap();
        let _ = copy_to_user(rr_root, recv_ptr, &msg.bytes);
        (*endpoint_ptr(ep)).refs -= 1;
        {
            let rt = &mut *task_ptr(r);
            rt.recv_reply_slot = NO_OBJ;
            rt.frame.regs[10] = 0;
        }
        EP_LOCKS[ep].release();
        crate::sched_mark_ready(r, hart);
        return FastResult::Return(0);
    }
    if ((*endpoint_ptr(ep)).count as usize) < MSG_DEPTH {
        ep_push_back(ep, msg);
        EP_LOCKS[ep].release();
        return FastResult::Return(0);
    }
    {
        let t = &mut *task_ptr(cur);
        t.frame.sepc = t.frame.sepc.wrapping_add(4);
        t.wait_msg = msg;
        t.state = TaskState::BlockedSend { ep: ep as u16 };
    }
    wq_push(addr_of_mut!((*endpoint_ptr(ep)).send_q), cur);
    (*endpoint_ptr(ep)).refs += 1;
    crate::sched_park_current(hart, cur);
    EP_LOCKS[ep].release();
    FastResult::Reschedule
}

/// Concurrent `SYS_RECV` / `SYS_NB_RECV` under `read_lock + EP_LOCKS[ep]`.
pub(crate) unsafe fn fast_sys_recv(
    cur: usize,
    hart: usize,
    handle: usize,
    ptr: usize,
    nonblocking: bool,
) -> FastResult {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_RECV as u32) {
        Ok(c) => c,
        Err(e) => return FastResult::Return(e),
    };
    let Some(root) = task_root(cur) else {
        return FastResult::Return(ERR_FAULT);
    };
    if !user_range_ok(root, ptr, MESSAGE_SIZE, true) {
        return FastResult::Return(ERR_FAULT);
    }
    let ep = cap.idx as usize;
    EP_LOCKS[ep].acquire(hart);
    if (*endpoint_ptr(ep)).count > 0 {
        let msg = (*endpoint_ptr(ep)).msgs[0];
        if msg.reply != NO_OBJ || msg.caps_count != 0 {
            EP_LOCKS[ep].release();
            return FastResult::Return(ERR_INVAL);
        }
        if copy_to_user(root, ptr, &msg.bytes).is_err() {
            EP_LOCKS[ep].release();
            return FastResult::Return(ERR_FAULT);
        }
        ep_pop_front(ep);
        promote_sender_locked(ep, hart);
        EP_LOCKS[ep].release();
        return FastResult::Return(0);
    }
    if nonblocking {
        EP_LOCKS[ep].release();
        return FastResult::Return(ERR_AGAIN);
    }
    {
        let t = &mut *task_ptr(cur);
        t.frame.sepc = t.frame.sepc.wrapping_add(4);
        t.state = TaskState::BlockedRecv { ep: ep as u16, ptr };
    }
    wq_push(addr_of_mut!((*endpoint_ptr(ep)).recv_q), cur);
    (*endpoint_ptr(ep)).refs += 1;
    crate::sched_park_current(hart, cur);
    EP_LOCKS[ep].release();
    FastResult::Reschedule
}

// ---------------------------------------------------------------------------
// Write-lock slowpaths (lifecycle creation, cap transfer, fault fallback).
// ---------------------------------------------------------------------------

pub(crate) unsafe fn sys_endpoint(cur: usize, auth_handle: usize) -> isize {
    if let Err(e) = lookup_rights(cur, auth_handle, KIND_AUTHORITY, RIGHT_ALLOC_IPC as u32) {
        return e;
    }
    let ep = match alloc_endpoint_object() {
        Ok(v) => v,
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

pub(crate) unsafe fn sys_send(cur: usize, handle: usize, ptr: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_SEND as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(root) = task_root(cur) else {
        return ERR_FAULT;
    };
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, ptr, &mut msg.bytes).is_err() {
        return ERR_FAULT;
    }
    let ep = cap.idx as usize;
    let hart = crate::arch::current_hart();

    loop {
        let rx = wq_pop(addr_of_mut!((*endpoint_ptr(ep)).recv_q));
        let Some(r) = rx else {
            break;
        };
        let recv_ptr = match (*task_ptr(r)).state {
            TaskState::BlockedRecv { ptr, .. } => ptr,
            _ => panic!("recv queue holds wrong state"),
        };
        (*task_ptr(r)).state = TaskState::Running;
        let ok = task_root(r)
            .map(|rr| copy_to_user(rr, recv_ptr, &msg.bytes).is_ok())
            .unwrap_or(false);
        obj_ref_dec(KIND_ENDPOINT, ep);
        if ok {
            let t = &mut *task_ptr(r);
            t.recv_reply_slot = NO_OBJ;
            t.frame.regs[10] = 0;
            crate::sched_mark_ready(r, hart);
            return 0;
        }
        finish_task_locked(r, status_fault(ERR_FAULT as usize), FinishKind::Faulted);
    }

    if ((*endpoint_ptr(ep)).count as usize) < MSG_DEPTH {
        ep_push_back(ep, msg);
        return 0;
    }
    {
        let t = &mut *task_ptr(cur);
        t.wait_msg = msg;
        t.state = TaskState::BlockedSend { ep: ep as u16 };
    }
    wq_push(addr_of_mut!((*endpoint_ptr(ep)).send_q), cur);
    obj_ref_inc(KIND_ENDPOINT, ep);
    0
}

unsafe fn finish_send_caps(cur: usize, ep: usize, mut msg: Message, slots: &[u16]) -> isize {
    for i in 0..slots.len() {
        let slot = slots[i] as usize;
        if slot >= MAX_CAPS || !cap_transferable_locked(cur, slot) {
            return ERR_BADF;
        }
        for j in 0..i {
            if slots[j] == slots[i] {
                return ERR_INVAL;
            }
        }
    }
    if ((*endpoint_ptr(ep)).count as usize) >= MSG_DEPTH {
        return ERR_AGAIN;
    }
    msg.caps_count = slots.len() as u8;
    for i in 0..slots.len() {
        let moved = cap_take_locked(cur, slots[i] as usize);
        msg.caps[i] = TransferredCap {
            kind: moved.kind,
            idx: moved.idx,
            gen: moved.gen,
            rights: moved.rights,
        };
    }
    ep_push_back(ep, msg);
    0
}

pub(crate) unsafe fn sys_send_caps(
    cur: usize,
    handle: usize,
    msg_ptr: usize,
    handles_ptr: usize,
    count: usize,
) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_SEND as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    if count > MAX_MSG_CAPS {
        return ERR_INVAL;
    }
    let Some(root) = task_root(cur) else {
        return ERR_FAULT;
    };
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, msg_ptr, &mut msg.bytes).is_err() {
        return ERR_FAULT;
    }
    let mut slots = [0u16; MAX_MSG_CAPS];
    if count != 0 {
        let mut raw = [0u8; 2 * MAX_MSG_CAPS];
        if copy_from_user(root, handles_ptr, &mut raw[..count * 2]).is_err() {
            return ERR_FAULT;
        }
        for i in 0..count {
            let slot = u16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]);
            if slot as usize >= MAX_CAPS || CAP_STAMPS[cur][slot as usize] != 1 {
                return ERR_BADF;
            }
            slots[i] = slot;
        }
    }
    finish_send_caps(cur, cap.idx as usize, msg, &slots[..count])
}

pub(crate) unsafe fn sys_send_caps_tagged(
    cur: usize,
    handle: usize,
    msg_ptr: usize,
    handles_ptr: usize,
    count: usize,
) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_SEND as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    if count > MAX_MSG_CAPS {
        return ERR_INVAL;
    }
    let Some(root) = task_root(cur) else {
        return ERR_FAULT;
    };
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, msg_ptr, &mut msg.bytes).is_err() {
        return ERR_FAULT;
    }
    let mut slots = [0u16; MAX_MSG_CAPS];
    if count != 0 {
        let mut raw = [0u8; 8 * MAX_MSG_CAPS];
        if copy_from_user(root, handles_ptr, &mut raw[..count * 8]).is_err() {
            return ERR_FAULT;
        }
        for i in 0..count {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&raw[i * 8..i * 8 + 8]);
            let encoded = u64::from_le_bytes(bytes) as usize;
            let Some(slot) = decode_handle(cur, encoded) else {
                return ERR_BADF;
            };
            slots[i] = slot as u16;
        }
    }
    finish_send_caps(cur, cap.idx as usize, msg, &slots[..count])
}

pub(crate) unsafe fn sys_recv_caps(
    cur: usize,
    handle: usize,
    msg_ptr: usize,
    slots_ptr: usize,
    slot_count: usize,
) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_RECV as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    if slot_count > MAX_MSG_CAPS {
        return ERR_INVAL;
    }
    let Some(root) = task_root(cur) else {
        return ERR_FAULT;
    };
    if !user_range_ok(root, msg_ptr, MESSAGE_SIZE, true) {
        return ERR_FAULT;
    }
    let mut slots = [0u16; MAX_MSG_CAPS];
    if slot_count != 0 {
        let mut raw = [0u8; 2 * MAX_MSG_CAPS];
        if copy_from_user(root, slots_ptr, &mut raw[..slot_count * 2]).is_err() {
            return ERR_FAULT;
        }
        for i in 0..slot_count {
            slots[i] = u16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]);
        }
    }
    let ep = cap.idx as usize;
    if (*endpoint_ptr(ep)).count == 0 {
        return ERR_AGAIN;
    }
    let msg = (*endpoint_ptr(ep)).msgs[0];
    if msg.caps_count as usize != slot_count {
        return ERR_INVAL;
    }
    for i in 0..slot_count {
        let s = slots[i] as usize;
        if s >= MAX_CAPS {
            return ERR_INVAL;
        }
        if (*task_ptr(cur)).caps[s].valid {
            return ERR_BUSY;
        }
        for j in 0..i {
            if slots[j] == slots[i] {
                return ERR_INVAL;
            }
        }
    }
    #[cfg(aista_fault_suite)]
    if take_injected_fault(2) {
        return ERR_FAULT;
    }
    if copy_to_user(root, msg_ptr, &msg.bytes).is_err() {
        return ERR_FAULT;
    }
    let mut installed = 0isize;
    for i in 0..slot_count {
        let c = msg.caps[i];
        let slot = cap_alloc_at_locked(
            cur,
            slots[i] as usize,
            c.kind,
            c.idx as usize,
            c.gen,
            c.rights,
            NO_PARENT,
            false,
        );
        if slot < 0 {
            panic!("RECV_CAPS installation failed after validation");
        }
        installed += 1;
    }
    ep_pop_front(ep);
    promote_sender_locked(ep, crate::arch::current_hart());
    installed
}

pub(crate) unsafe fn sys_recv(
    cur: usize,
    handle: usize,
    ptr: usize,
    nonblocking: bool,
) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_RECV as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(root) = task_root(cur) else {
        return ERR_FAULT;
    };
    if !user_range_ok(root, ptr, MESSAGE_SIZE, true) {
        return ERR_FAULT;
    }
    let ep = cap.idx as usize;
    let count = (*endpoint_ptr(ep)).count;
    if count > 0 {
        let msg = (*endpoint_ptr(ep)).msgs[0];
        if msg.reply != NO_OBJ || msg.caps_count != 0 {
            return ERR_INVAL;
        }
        if copy_to_user(root, ptr, &msg.bytes).is_err() {
            return ERR_FAULT;
        }
        ep_pop_front(ep);
        promote_sender_locked(ep, crate::arch::current_hart());
        return 0;
    }
    if nonblocking {
        return ERR_AGAIN;
    }
    {
        let t = &mut *task_ptr(cur);
        t.state = TaskState::BlockedRecv { ep: ep as u16, ptr };
    }
    wq_push(addr_of_mut!((*endpoint_ptr(ep)).recv_q), cur);
    obj_ref_inc(KIND_ENDPOINT, ep);
    0
}

pub(crate) unsafe fn sys_call(cur: usize, handle: usize, send_ptr: usize, recv_ptr: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_SEND as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(root) = task_root(cur) else {
        return ERR_FAULT;
    };
    if !user_range_ok(root, recv_ptr, MESSAGE_SIZE, true) {
        return ERR_FAULT;
    }
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, send_ptr, &mut msg.bytes).is_err() {
        return ERR_FAULT;
    }
    let ep = cap.idx as usize;
    if ((*endpoint_ptr(ep)).count as usize) >= MSG_DEPTH {
        return ERR_AGAIN;
    }
    let hart = crate::arch::current_hart();
    let Some(ridx) = alloc_reply_atomic(cur, recv_ptr, hart) else {
        return ERR_NOMEM;
    };
    msg.reply = ridx as u16;
    let rid = ridx as u16;
    {
        let t = &mut *task_ptr(cur);
        t.state = TaskState::BlockedReply {
            reply: rid,
            ptr: recv_ptr,
        };
    }

    let head = (*endpoint_ptr(ep)).recv_q.head;
    if head != NO_OBJ {
        let rr = head as usize;
        let reserved = (*task_ptr(rr)).recv_reply_slot;
        if reserved != NO_OBJ {
            let recv_ptr = match (*task_ptr(rr)).state {
                TaskState::BlockedRecv { ptr, .. } => ptr,
                _ => panic!("recv queue holds wrong state"),
            };
            wq_pop(addr_of_mut!((*endpoint_ptr(ep)).recv_q));
            (*task_ptr(rr)).state = TaskState::Running;
            let ok = task_root(rr)
                .map(|r| copy_to_user(r, recv_ptr, &msg.bytes).is_ok())
                .unwrap_or(false);
            let installed = if ok {
                let r = &*reply_ptr(ridx);
                cap_alloc_at_tagged_locked(
                    rr,
                    reserved as usize,
                    KIND_REPLY,
                    ridx,
                    r.gen,
                    0,
                    NO_PARENT,
                    true,
                )
            } else {
                ERR_FAULT
            };
            obj_ref_dec(KIND_ENDPOINT, ep);
            if installed >= 0 {
                {
                    let t = &mut *task_ptr(rr);
                    t.recv_reply_slot = NO_OBJ;
                    t.frame.regs[10] = installed as usize;
                }
                crate::sched_mark_ready(rr, hart);
                obj_ref_dec(KIND_REPLY, ridx);
                return 0;
            }
            finish_task_locked(rr, status_fault(ERR_FAULT as usize), FinishKind::Faulted);
            obj_ref_dec(KIND_REPLY, ridx);
            return 0;
        }
    }

    ep_push_back(ep, msg);
    0
}

pub(crate) unsafe fn sys_recv_reply(cur: usize, handle: usize, ptr: usize, slot: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_RECV as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    if slot >= MAX_CAPS {
        return ERR_INVAL;
    }
    let Some(root) = task_root(cur) else {
        return ERR_FAULT;
    };
    if !user_range_ok(root, ptr, MESSAGE_SIZE, true) {
        return ERR_FAULT;
    }
    if (*task_ptr(cur)).caps[slot].valid {
        return ERR_BUSY;
    }
    let ep = cap.idx as usize;
    if (*endpoint_ptr(ep)).count > 0 {
        let msg = (*endpoint_ptr(ep)).msgs[0];
        if msg.caps_count != 0 {
            return ERR_INVAL;
        }
        #[cfg(aista_fault_suite)]
        if take_injected_fault(1) {
            return ERR_FAULT;
        }
        if copy_to_user(root, ptr, &msg.bytes).is_err() {
            return ERR_FAULT;
        }
        if msg.reply != NO_OBJ {
            let ridx = msg.reply as usize;
            let gen = (*reply_ptr(ridx)).gen;
            let installed =
                cap_alloc_at_tagged_locked(cur, slot, KIND_REPLY, ridx, gen, 0, NO_PARENT, true);
            if installed < 0 {
                return installed;
            }
            ep_pop_front(ep);
            obj_ref_dec(KIND_REPLY, ridx);
            promote_sender_locked(ep, crate::arch::current_hart());
            return installed;
        }
        ep_pop_front(ep);
        promote_sender_locked(ep, crate::arch::current_hart());
        return 0;
    }
    {
        let t = &mut *task_ptr(cur);
        t.state = TaskState::BlockedRecv { ep: ep as u16, ptr };
        t.recv_reply_slot = slot as u16;
    }
    wq_push(addr_of_mut!((*endpoint_ptr(ep)).recv_q), cur);
    obj_ref_inc(KIND_ENDPOINT, ep);
    0
}

pub(crate) unsafe fn sys_reply(cur: usize, handle: usize, ptr: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_REPLY, 0) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(reply_slot) = decode_handle(cur, handle) else {
        return ERR_BADF;
    };
    let Some(root) = task_root(cur) else {
        return ERR_FAULT;
    };
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, ptr, &mut msg.bytes).is_err() {
        return ERR_FAULT;
    }
    let ridx = cap.idx as usize;
    let (replied, cancelled, caller, cptr) = {
        let r = &*reply_ptr(ridx);
        (r.replied, r.cancelled, r.caller, r.caller_ptr)
    };
    if replied || cancelled || caller == NO_OBJ || caller as usize >= MAX_TASKS {
        cap_remove_locked(cur, reply_slot);
        return ERR_NOENT;
    }
    let c = caller as usize;
    let still_waiting = match (*task_ptr(c)).state {
        TaskState::BlockedReply { reply, .. } => reply as usize == ridx,
        _ => false,
    };
    if !still_waiting {
        cap_remove_locked(cur, reply_slot);
        return ERR_NOENT;
    }
    {
        let r = &mut *reply_ptr(ridx);
        r.replied = true;
        r.caller = NO_OBJ;
        r.caller_ptr = 0;
    }
    let ok = task_root(c)
        .map(|r| copy_to_user(r, cptr, &msg.bytes).is_ok())
        .unwrap_or(false);
    if ok {
        (*task_ptr(c)).frame.regs[10] = 0;
        crate::sched_mark_ready(c, crate::arch::current_hart());
    } else {
        (*task_ptr(c)).state = TaskState::Running;
        finish_task_locked(c, status_fault(ERR_FAULT as usize), FinishKind::Faulted);
    }
    cap_remove_locked(cur, reply_slot);
    0
}
