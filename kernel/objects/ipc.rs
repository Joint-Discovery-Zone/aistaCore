//! Synchronous IPC endpoints, one-shot Call/Reply RPC, and atomic
//! capability-bearing message transfer.

use super::*;
use crate::memory::*;
use aista_abi::*;
use core::ptr::addr_of_mut;

/// Last reference to a Reply object disappeared. If the call is still pending
/// and its caller is alive, wake it with `ERR_NOENT` instead of deadlocking.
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
    if wake_error && (caller as usize) < MAX_TASKS {
        let c = caller as usize;
        if let TaskState::BlockedReply { reply, .. } = (*task_ptr(c)).state {
            if reply as usize == idx && !(*task_ptr(c)).kill_pending {
                let t = &mut *task_ptr(c);
                t.state = TaskState::Ready;
                t.frame.regs[10] = ERR_NOENT as usize;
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

pub(crate) unsafe fn promote_sender_locked(ep: usize) {
    let sender = wq_pop(addr_of_mut!((*endpoint_ptr(ep)).send_q));
    let Some(s) = sender else {
        return;
    };
    let msg = (*task_ptr(s)).wait_msg;
    ep_push_back(ep, msg);
    {
        let t = &mut *task_ptr(s);
        t.state = TaskState::Ready;
        t.frame.regs[10] = 0;
    }
    obj_ref_dec(KIND_ENDPOINT, ep);
}

unsafe fn alloc_endpoint_object() -> Result<usize, isize> {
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
    Ok(ep)
}

unsafe fn alloc_reply(cur: usize, ptr: usize) -> Option<usize> {
    for i in 0..MAX_REPLIES {
        let r = &mut *reply_ptr(i);
        if !r.used {
            r.used = true;
            r.gen = next_gen16(r.gen);
            r.refs = 1; // owned by the pending call message
            r.replied = false;
            r.cancelled = false;
            r.caller = cur as u16;
            r.caller_ptr = ptr;
            return Some(i);
        }
    }
    None
}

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

    // Direct rendezvous with a blocked receiver avoids buffering.
    loop {
        let rx = wq_pop(addr_of_mut!((*endpoint_ptr(ep)).recv_q));
        let Some(r) = rx else {
            break;
        };
        let recv_ptr = match (*task_ptr(r)).state {
            TaskState::BlockedRecv { ptr, .. } => ptr,
            _ => panic!("recv queue holds wrong state"),
        };
        {
            let t = &mut *task_ptr(r);
            t.state = TaskState::Running;
        }
        let ok = task_root(r)
            .map(|rr| copy_to_user(rr, recv_ptr, &msg.bytes).is_ok())
            .unwrap_or(false);
        obj_ref_dec(KIND_ENDPOINT, ep);
        if ok {
            let t = &mut *task_ptr(r);
            t.recv_reply_slot = NO_OBJ;
            t.state = TaskState::Ready;
            t.frame.regs[10] = 0;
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
    promote_sender_locked(ep);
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
        promote_sender_locked(ep);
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
    let Some(ridx) = alloc_reply(cur, recv_ptr) else {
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

    // Direct delivery to a receiver already blocked in RECV_REPLY.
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
                // Honor the exact receiver-selected destination slot.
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
                    t.state = TaskState::Ready;
                    t.frame.regs[10] = installed as usize;
                }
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
            promote_sender_locked(ep);
            return installed;
        }
        ep_pop_front(ep);
        promote_sender_locked(ep);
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
        let t = &mut *task_ptr(c);
        t.state = TaskState::Ready;
        t.frame.regs[10] = 0;
    } else {
        (*task_ptr(c)).state = TaskState::Running;
        finish_task_locked(c, status_fault(ERR_FAULT as usize), FinishKind::Faulted);
    }
    cap_remove_locked(cur, reply_slot);
    0
}
