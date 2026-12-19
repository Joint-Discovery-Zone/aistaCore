//! Syscall entry implementations and dispatch.
use super::*;

/// Bound per-task console output to prevent an unprivileged task from
/// monopolizing the serial console indefinitely.
pub(crate) const MAX_LOG_BYTES_PER_TASK: u32 = 8192;

pub(crate) unsafe fn sys_log(cur: usize, ptr: usize, len: usize) -> isize {
    if len > 512 {
        return ERR_INVAL;
    }
    if (*task_ptr(cur)).log_bytes.saturating_add(len as u32) > MAX_LOG_BYTES_PER_TASK {
        return ERR_PERM;
    }
    let Some(root) = task_root(cur) else { return ERR_FAULT };
    let mut buf = [0u8; 512];
    if copy_from_user(root, ptr, &mut buf[..len]).is_err() {
        return ERR_FAULT;
    }
    for b in &mut buf[..len] {
        if *b != b'\n' && *b != b'\r' && *b != b'\t' && !(0x20..=0x7e).contains(b) {
            *b = b'?';
        }
    }
    (*task_ptr(cur)).log_bytes += len as u32;
    // Serial output is slow; do not hold KERNEL_LOCK while writing SBI console.
    // The buffer lives on this hart's kernel stack and CONSOLE_LOCK keeps the
    // line atomic with respect to other user and kernel log lines.
    KERNEL_LOCK.release();
    log(&buf[..len]);
    KERNEL_LOCK.acquire();
    0
}

/// Dispatch a syscall. Called with KERNEL_LOCK held; `cur` is Running on `hart`.
pub unsafe fn sys_dispatch(
    cur: usize,
    hart: usize,
    n: usize,
    a0: usize,
    a1: usize,
    a2: usize,
    a3: usize,
    a4: usize,
) -> isize {
    match n {
        SYS_LOG => sys_log(cur, a0, a1),
        SYS_EXIT => sys_exit(cur, a0),
        SYS_YIELD => sys_yield(cur),
        SYS_HARTID => hart as isize,
        SYS_ENDPOINT => sys_endpoint(cur, a0),
        SYS_DERIVE => sys_derive(cur, a0, a1),
        SYS_CAP_DELETE => sys_cap_delete(cur, a0),
        SYS_REVOKE => sys_revoke(cur, a0),
        SYS_CAP_GRANT => sys_cap_grant(cur, a0, a1, a2, a3),
        SYS_AS_CREATE => sys_as_create(cur, a0),
        SYS_FRAME_ALLOC => sys_frame_alloc(cur, a0),
        SYS_FRAME_WRITE => sys_frame_write(cur, a0, a1, a2, a3),
        SYS_MAP => sys_map(cur, hart, a0, a1, a2, a3),
        SYS_UNMAP => sys_unmap(cur, hart, a0, a1),
        SYS_PROTECT => sys_protect(cur, hart, a0, a1, a2),
        SYS_TASK_CREATE => sys_task_create(cur, a0, a1, a2, a3, a4),
        SYS_TASK_START => sys_task_start(cur, a0),
        SYS_TASK_WAIT => sys_task_wait(cur, a0, a1),
        SYS_TASK_KILL => sys_task_kill(cur, a0),
        SYS_NOTIFY_CREATE => sys_notify_create(cur, a0),
        SYS_NOTIFY_SIGNAL => sys_notify_signal(cur, a0, a1),
        SYS_NOTIFY_WAIT => sys_notify_wait(cur, a0, a1),
        SYS_IRQ_CREATE => sys_irq_create(cur, a0, a1),
        SYS_NOTIFY_ACK => sys_notify_ack(cur, a0),
        SYS_SEND => sys_send(cur, a0, a1),
        SYS_RECV => sys_recv(cur, a0, a1, false),
        SYS_NB_RECV => sys_recv(cur, a0, a1, true),
        _ => ERR_NOSYS,
    }
}
