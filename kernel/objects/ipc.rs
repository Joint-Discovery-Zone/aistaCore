//! Synchronous endpoint IPC.
use super::*;
use core::ptr::addr_of_mut;

pub(crate) static mut ENDPOINTS: [Endpoint; MAX_ENDPOINTS] = [EMPTY_ENDPOINT; MAX_ENDPOINTS];

pub unsafe fn endpoint_ptr(idx: usize) -> *mut Endpoint {
    (addr_of_mut!(ENDPOINTS) as *mut Endpoint).add(idx)
}

// ---------------------------------------------------------------------------
// Endpoint message buffers and wait-queue promotion.
// ---------------------------------------------------------------------------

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
    let Some(s) = sender else { return };
    let msg = (*task_ptr(s)).wait_msg;
    ep_push_back(ep, msg);
    {
        let t = &mut *task_ptr(s);
        t.state = TaskState::Ready;
        t.frame.regs[10] = 0;
    }
    obj_ref_dec(KIND_ENDPOINT, ep);
}

pub(crate) unsafe fn alloc_endpoint_object() -> Result<isize, isize> {
    // Caller is the task receiving the capability.
    let mut free = None;
    for i in 0..MAX_ENDPOINTS {
        if !(*endpoint_ptr(i)).used {
            free = Some(i);
            break;
        }
    }
    let Some(ep) = free else { return Err(ERR_NOMEM) };
    let e = &mut *endpoint_ptr(ep);
    e.used = true;
    e.gen = next_gen16(e.gen);
    e.refs = 1;
    e.count = 0;
    e.msgs = [EMPTY_MSG; MSG_DEPTH];
    e.send_q = EMPTY_WAIT_QUEUE;
    e.recv_q = EMPTY_WAIT_QUEUE;
    Ok(ep as isize)
}

pub(crate) unsafe fn sys_send(cur: usize, handle: usize, ptr: usize) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_SEND as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    let mut msg = EMPTY_MSG;
    if copy_from_user(root, ptr, &mut msg.bytes).is_err() {
        return ERR_FAULT;
    }
    let ep = cap.idx as usize;

    // Direct rendezvous with a blocked receiver avoids buffering.
    loop {
        let rx = wq_pop(addr_of_mut!((*endpoint_ptr(ep)).recv_q));
        let Some(r) = rx else { break };
        let recv_ptr = match (*task_ptr(r)).state {
            TaskState::BlockedRecv { ptr, .. } => ptr,
            _ => panic!("recv queue holds wrong state"),
        };
        {
            let t = &mut *task_ptr(r);
            t.state = TaskState::Running; // transient unowned task while copying
        }
        let ok = task_root(r)
            .map(|rr| copy_to_user(rr, recv_ptr, &msg.bytes).is_ok())
            .unwrap_or(false);
        obj_ref_dec(KIND_ENDPOINT, ep);
        if ok {
            let t = &mut *task_ptr(r);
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
    let _ = obj_ref_inc(KIND_ENDPOINT, ep);
    0
}

pub(crate) unsafe fn sys_recv(cur: usize, handle: usize, ptr: usize, nonblocking: bool) -> isize {
    let cap = match lookup_rights(cur, handle, KIND_ENDPOINT, RIGHT_RECV as u32) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    if !user_range_ok(root, ptr, MESSAGE_SIZE, true) {
        return ERR_FAULT;
    }
    let ep = cap.idx as usize;
    let count = (*endpoint_ptr(ep)).count;
    if count > 0 {
        let msg = (*endpoint_ptr(ep)).msgs[0];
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
    let _ = obj_ref_inc(KIND_ENDPOINT, ep);
    0
}
