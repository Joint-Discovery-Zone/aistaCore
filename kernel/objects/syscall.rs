//! Syscall dispatch and fixed-pool occupancy observation.

use super::*;
use crate::arch;
use crate::memory::*;
use aista_abi::*;

pub(crate) unsafe fn sys_accounting(
    a0: usize,
    a1: usize,
    a2: usize,
    a3: usize,
    a4: usize,
) -> isize {
    if (a0 | a1 | a2 | a3 | a4) != 0 {
        return ERR_INVAL;
    }
    let mut tasks = 0usize;
    for t in TASKS.iter() {
        if !matches!(t.state, TaskState::Unused) {
            tasks += 1;
        }
    }
    let endpoints = ENDPOINTS.iter().filter(|e| e.used).count();
    let notifications = NOTIFICATIONS.iter().filter(|n| n.used).count();
    let spaces = ADDRESS_SPACES.iter().filter(|a| a.used).count();
    let mut frames = 0usize;
    let mut arena = 0usize;
    for i in 0..ARENA_PAGES {
        if PAGE_USED[i] {
            arena += 1;
            if PAGE_IS_FRAME[i] {
                frames += 1;
            }
        }
    }
    // Clamp arena/frames at 255 in this legacy 6-byte packed form to prevent
    // bit-8 spillover into adjacent fields; full u64 values use SYS_ACCOUNTING_INFO.
    let f_byte = frames.min(255) as u64;
    let a_byte = arena.min(255) as u64;
    ((tasks.min(255) as u64)
        | ((endpoints.min(255) as u64) << 8)
        | ((notifications.min(255) as u64) << 16)
        | ((spaces.min(255) as u64) << 24)
        | (f_byte << 32)
        | (a_byte << 40)) as isize
}

pub(crate) unsafe fn sys_accounting_info(cur: usize, out_ptr: usize, len: usize) -> isize {
    if len != ACCOUNTING_INFO_SIZE {
        return ERR_INVAL;
    }
    let Some(root) = task_root(cur) else {
        return ERR_FAULT;
    };
    let mut tasks = 0u64;
    for t in TASKS.iter() {
        if !matches!(t.state, TaskState::Unused) {
            tasks += 1;
        }
    }
    let endpoints = ENDPOINTS.iter().filter(|e| e.used).count() as u64;
    let notifications = NOTIFICATIONS.iter().filter(|n| n.used).count() as u64;
    let spaces = ADDRESS_SPACES.iter().filter(|a| a.used).count() as u64;
    let replies = REPLIES.iter().filter(|r| r.used).count() as u64;
    let mmios = MMIOS.iter().filter(|m| m.used).count() as u64;
    let untypeds = UNTYPEDS.iter().filter(|u| u.used).count() as u64;
    let mut frames = 0u64;
    let mut arena = 0u64;
    for i in 0..ARENA_PAGES {
        if PAGE_USED[i] {
            arena += 1;
            if PAGE_IS_FRAME[i] {
                frames += 1;
            }
        }
    }
    let info = AccountingInfo {
        abi_version: ABI_VERSION as u64,
        tasks_used: tasks,
        tasks_max: MAX_TASKS as u64,
        endpoints_used: endpoints,
        notifications_used: notifications,
        as_used: spaces,
        replies_used: replies,
        mmios_used: mmios,
        untyped_used: untypeds,
        arena_pages_used: arena,
        arena_pages_total: ARENA_PAGES as u64,
        user_frames_used: frames,
        pt_pages_used: PT_PAGES_USED as u64,
        banked_frames: banked_frame_count() as u64,
        untyped_pages_reserved: untyped_pages_reserved() as u64,
        kernel_static_bytes: (arch::hart_stacks_total_bytes() + object_pools_static_bytes()) as u64,
    };
    let bytes = core::slice::from_raw_parts(
        (&info as *const AccountingInfo) as *const u8,
        ACCOUNTING_INFO_SIZE,
    );
    if copy_to_user(root, out_ptr, bytes).is_err() {
        return ERR_FAULT;
    }
    0
}

/// Dispatch a syscall. Called with exclusive kernel state lock held;
/// `cur` is Running on `hart`.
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
        SYS_FRAME_DONATE => sys_frame_donate(cur, a0),
        SYS_MAP => sys_map(cur, hart, a0, a1, a2, a3),
        SYS_UNMAP => sys_unmap(cur, hart, a0, a1),
        SYS_PROTECT => sys_protect(cur, hart, a0, a1, a2),
        SYS_TASK_CREATE => sys_task_create(cur, a0, a1, a2, a3, a4),
        SYS_TASK_START => sys_task_start(cur, a0),
        SYS_TASK_WAIT => sys_task_wait(cur, a0, a1),
        SYS_TASK_KILL => sys_task_kill(cur, a0),
        SYS_NOTIFY_CREATE => sys_notify_create(cur, a0),
        SYS_NOTIFY_SIGNAL => sys_notify_signal(cur, a0, a1),
        SYS_NOTIFY_WAIT => sys_notify_wait(cur, a0, a1, u64::MAX, 0),
        SYS_NOTIFY_WAIT_MASK => sys_notify_wait(cur, a0, a1, a2 as u64, a3),
        SYS_NOTIFY_POLL => {
            if a3 != 0 {
                ERR_INVAL
            } else {
                sys_notify_wait(cur, a0, a1, a2 as u64, 1)
            }
        }
        SYS_IRQ_CREATE => sys_irq_create(cur, a0, a1),
        SYS_NOTIFY_ACK => sys_notify_ack(cur, a0),
        SYS_SEND => sys_send(cur, a0, a1),
        SYS_RECV => sys_recv(cur, a0, a1, false),
        SYS_NB_RECV => sys_recv(cur, a0, a1, true),
        SYS_CALL => sys_call(cur, a0, a1, a2),
        SYS_RECV_REPLY => sys_recv_reply(cur, a0, a1, a2),
        SYS_REPLY => sys_reply(cur, a0, a1),
        SYS_CAP_SEND => sys_send_caps(cur, a0, a1, a2, a3),
        SYS_CAP_SEND_TAGGED => sys_send_caps_tagged(cur, a0, a1, a2, a3),
        SYS_RECV_CAPS => sys_recv_caps(cur, a0, a1, a2, a3),
        SYS_MMIO_CREATE => sys_mmio_create(cur, a0, a1, a2),
        SYS_MMIO_MAP => sys_mmio_map(cur, hart, a0, a1, a2, a3),
        SYS_RDTIME => arch::read_time() as isize,
        SYS_CAP_RESOLVE => sys_cap_resolve(cur, a0),
        SYS_SCHED_POLICY => sys_sched_policy(cur, a0, a1),
        SYS_TASK_PRIORITY => sys_task_priority(cur, a0, a1),
        SYS_ACCOUNTING => sys_accounting(a0, a1, a2, a3, a4),
        SYS_UNTYPED_CREATE => sys_untyped_create(cur, a0, a1),
        SYS_UNTYPED_RETYPE => sys_untyped_retype(cur, a0, a1, a2),
        SYS_ACCOUNTING_INFO => sys_accounting_info(cur, a0, a1),
        SYS_TASK_AFFINITY => sys_task_affinity(cur, a0, a1),
        SYS_FRAME_DMA_ADDR => sys_frame_dma_addr(cur, a0, a1),
        #[cfg(aista_fault_suite)]
        SYS_TEST_FAULT if a1 == 0 && a2 == 0 && a3 == 0 && a4 == 0 => {
            // site 0 maps to 1 (RECV_REPLY copy fault) for backward compatibility.
            let site = if a0 == 0 { 1 } else { a0 };
            INJECT_FAULT_SITE.store(site, core::sync::atomic::Ordering::SeqCst);
            0
        }
        _ => ERR_NOSYS,
    }
}
