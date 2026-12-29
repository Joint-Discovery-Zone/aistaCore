//! aistaCore: a preemptive RV64 microkernel for QEMU `virt`.
//!
//! Architecture-specific code lives in `arch::riscv64`; synchronization in
//! `sync`; physical memory and Sv39 paging in `memory`; capabilities, IPC,
//! notifications, and task lifecycle in `objects`. All program loading,
//! drivers, memory policy, and services live in U-mode tasks.
#![no_std]
#![no_main]
#![allow(static_mut_refs)]

mod arch;
mod memory;
mod objects;
mod sync;

use aista_abi::*;
use arch::{ConsoleGuard, TrapFrame, MAX_HARTS};
use core::panic::PanicInfo;
use core::ptr::{addr_of, addr_of_mut};
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use memory::*;
use objects::*;
use sync::{PerHartRwLock, TicketLock};

pub(crate) const NO_TASK: usize = usize::MAX;

pub(crate) static KERNEL_RW: PerHartRwLock = PerHartRwLock::new();
pub(crate) static SCHED_LOCK: TicketLock = TicketLock::new();

/// Exact task-state bitmasks updated under `SCHED_LOCK` (readable lock-free
/// by idle harts to avoid spinlock thrashing).
static READY_MASK: AtomicU32 = AtomicU32::new(0);
static RUNNING_MASK: AtomicU32 = AtomicU32::new(0);
/// Per-hart ready hints accounting for task affinity masks.
static HART_READY_MASK: [AtomicU32; MAX_HARTS] = [
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(0),
];
/// Harts currently parked inside hardware `wfi` (external-IRQ sleep).
static WFI_IDLE_MASK: AtomicUsize = AtomicUsize::new(0);

/// Synchronous generation-based SMP TLB shootdown.
static TLB_GENERATION: AtomicU64 = AtomicU64::new(0);
static TLB_ACK: [AtomicU64; MAX_HARTS] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];
static BOOT_HART: AtomicUsize = AtomicUsize::new(usize::MAX);
static BOOT_RELEASE: AtomicBool = AtomicBool::new(false);
static ONLINE_COUNT: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ONLINE_MASK: AtomicUsize = AtomicUsize::new(0);

#[inline]
pub(crate) fn service_tlb_pending(hart: usize) {
    if hart >= MAX_HARTS {
        return;
    }
    let gen = TLB_GENERATION.load(Ordering::Acquire);
    if TLB_ACK[hart].load(Ordering::Relaxed) != gen {
        flush_local_tlb();
        TLB_ACK[hart].store(gen, Ordering::Release);
    }
}

/// Perform a synchronous global TLB invalidation request. Must be called with
/// exclusive `KERNEL_RW.write_lock` held. Every online hart acknowledges only
/// after its local `sfence.vma`.
pub(crate) fn tlb_shootdown_locked(hart: usize) {
    flush_local_tlb();
    let generation = TLB_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    TLB_ACK[hart].store(generation, Ordering::Release);
    let online = ONLINE_MASK.load(Ordering::Acquire);
    for remote in 0..MAX_HARTS {
        if remote != hart && (online & (1usize << remote)) != 0 {
            arch::send_ipi(remote);
        }
    }
    for remote in 0..MAX_HARTS {
        if remote == hart || (online & (1usize << remote)) == 0 {
            continue;
        }
        while TLB_ACK[remote].load(Ordering::Acquire) < generation {
            core::hint::spin_loop();
        }
    }
}

pub(crate) static mut HART_CURRENT: [usize; MAX_HARTS] = [NO_TASK; MAX_HARTS];
pub(crate) static mut HART_USED: [bool; MAX_HARTS] = [false; MAX_HARTS];
static mut SCAN_CURSOR: usize = 0;

static INIT_IMAGE: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/init.bin"));

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    {
        let g = ConsoleGuard::acquire();
        g.write_bytes(b"aista: KERNEL PANIC ");
        if let Some(message) = info.message().as_str() {
            g.write_bytes(message.as_bytes());
        }
        if let Some(location) = info.location() {
            g.write_bytes(b" at line ");
            g.write_dec(location.line() as u64);
        }
        g.write_bytes(b"\n");
    }
    arch::shutdown();
}

// ---------------------------------------------------------------------------
// Scheduler state and lock-separated transitions (all protected by SCHED_LOCK).
// ---------------------------------------------------------------------------

pub(crate) const SCHED_ROUND_ROBIN: usize = 0;
pub(crate) const SCHED_FIXED_PRIORITY: usize = 1;
pub(crate) static SCHEDULER_POLICY: AtomicUsize = AtomicUsize::new(SCHED_ROUND_ROBIN);

#[inline]
pub(crate) fn task_allowed_on_hart(affinity: u8, hart: usize) -> bool {
    affinity == 0 || (affinity & (1u8 << hart)) != 0
}

#[inline]
fn wake_wfi_harts(affinity: u8) {
    let sleeping = WFI_IDLE_MASK.load(Ordering::Acquire);
    if sleeping == 0 {
        return;
    }
    for h in 0..MAX_HARTS {
        if (sleeping & (1usize << h)) != 0 && task_allowed_on_hart(affinity, h) {
            arch::send_ipi(h);
        }
    }
}

/// Transition task `idx` into `TaskState::Ready` and update ready bitmasks.
pub(crate) unsafe fn sched_mark_ready(idx: usize, hart: usize) {
    let bit = 1u32 << idx;
    let affinity = (*task_ptr(idx)).affinity;
    SCHED_LOCK.acquire(hart);
    (*task_ptr(idx)).state = TaskState::Ready;
    READY_MASK.fetch_or(bit, Ordering::Release);
    for h in 0..MAX_HARTS {
        if task_allowed_on_hart(affinity, h) {
            HART_READY_MASK[h].fetch_or(bit, Ordering::Release);
        }
    }
    SCHED_LOCK.release();
    wake_wfi_harts(affinity);
}

/// Detach `cur` from `hart` (caller has already updated `cur.state` to Blocked).
pub(crate) unsafe fn sched_park_current(hart: usize, cur: usize) {
    let bit = 1u32 << cur;
    SCHED_LOCK.acquire(hart);
    if HART_CURRENT[hart] == cur {
        HART_CURRENT[hart] = NO_TASK;
    }
    RUNNING_MASK.fetch_and(!bit, Ordering::Release);
    SCHED_LOCK.release();
}

/// Preempt `cur` on `hart`: Running -> Ready, clear `HART_CURRENT[hart]`.
unsafe fn sched_preempt_current(hart: usize, cur: usize) {
    let bit = 1u32 << cur;
    let affinity = (*task_ptr(cur)).affinity;
    SCHED_LOCK.acquire(hart);
    if HART_CURRENT[hart] == cur {
        HART_CURRENT[hart] = NO_TASK;
    }
    RUNNING_MASK.fetch_and(!bit, Ordering::AcqRel);
    (*task_ptr(cur)).state = TaskState::Ready;
    READY_MASK.fetch_or(bit, Ordering::Release);
    for h in 0..MAX_HARTS {
        if task_allowed_on_hart(affinity, h) {
            HART_READY_MASK[h].fetch_or(bit, Ordering::Release);
        }
    }
    SCHED_LOCK.release();
    wake_wfi_harts(affinity);
}

/// Clear all scheduler masks for a dying/exiting task `idx`.
pub(crate) unsafe fn sched_clear_task(idx: usize, hart: usize) {
    let bit = !(1u32 << idx);
    SCHED_LOCK.acquire(hart);
    READY_MASK.fetch_and(bit, Ordering::Release);
    RUNNING_MASK.fetch_and(bit, Ordering::Release);
    for h in 0..MAX_HARTS {
        HART_READY_MASK[h].fetch_and(bit, Ordering::Release);
        if HART_CURRENT[h] == idx {
            HART_CURRENT[h] = NO_TASK;
        }
    }
    SCHED_LOCK.release();
}

/// Update `HART_READY_MASK` when a live task's affinity changes (under `write_lock`).
#[allow(dead_code)]
pub(crate) unsafe fn sched_refresh_affinity(idx: usize, hart: usize) {
    let bit = 1u32 << idx;
    let affinity = (*task_ptr(idx)).affinity;
    SCHED_LOCK.acquire(hart);
    if (READY_MASK.load(Ordering::Relaxed) & bit) != 0 {
        for h in 0..MAX_HARTS {
            if task_allowed_on_hart(affinity, h) {
                HART_READY_MASK[h].fetch_or(bit, Ordering::Release);
            } else {
                HART_READY_MASK[h].fetch_and(!bit, Ordering::Release);
            }
        }
    }
    SCHED_LOCK.release();
    wake_wfi_harts(affinity);
}

/// Check if direct IPC handoff from `cur` to `target` on `hart` respects both
/// affinity and the active scheduling policy.
pub(crate) unsafe fn sched_can_handoff(hart: usize, target: usize) -> bool {
    let t = &*task_ptr(target);
    if !task_allowed_on_hart(t.affinity, hart) {
        return false;
    }
    if SCHEDULER_POLICY.load(Ordering::Relaxed) == SCHED_FIXED_PRIORITY {
        // Under FixedPriority, only direct-handoff if no higher-priority task
        // is already waiting to run on this hart.
        let hready = HART_READY_MASK[hart].load(Ordering::Acquire);
        if hready != 0 {
            return false;
        }
    }
    true
}

/// Atomically swap `HART_CURRENT[hart]` from `old_task` (now Blocked) directly
/// to `new_task` (becoming Running) without touching `READY_MASK`.
pub(crate) unsafe fn sched_handoff_to(hart: usize, old_task: usize, new_task: usize) {
    let old_bit = 1u32 << old_task;
    let new_bit = 1u32 << new_task;
    SCHED_LOCK.acquire(hart);
    (*task_ptr(new_task)).state = TaskState::Running;
    HART_CURRENT[hart] = new_task;
    HART_USED[hart] = true;
    let cur_run = RUNNING_MASK.load(Ordering::Relaxed);
    RUNNING_MASK.store((cur_run & !old_bit) | new_bit, Ordering::Release);
    SCHED_LOCK.release();
}

/// Pick the next runnable task allowed on `hart` using O(1) bitmask fast-check.
unsafe fn sched_pick_ready(hart: usize) -> Option<usize> {
    if HART_READY_MASK[hart].load(Ordering::Acquire) == 0 {
        return None;
    }
    SCHED_LOCK.acquire(hart);
    let ready = HART_READY_MASK[hart].load(Ordering::Relaxed);
    if ready == 0 {
        SCHED_LOCK.release();
        return None;
    }
    let policy = SCHEDULER_POLICY.load(Ordering::Relaxed);
    let mut chosen = None;
    if policy == SCHED_FIXED_PRIORITY {
        let mut best_priority = 0u8;
        for off in 0..MAX_TASKS {
            let idx = (SCAN_CURSOR + off) % MAX_TASKS;
            if (ready & (1u32 << idx)) != 0 {
                let t = &*task_ptr(idx);
                if t.state == TaskState::Ready
                    && task_allowed_on_hart(t.affinity, hart)
                    && (chosen.is_none() || t.priority > best_priority)
                {
                    chosen = Some(idx);
                    best_priority = t.priority;
                }
            }
        }
    } else {
        for off in 0..MAX_TASKS {
            let idx = (SCAN_CURSOR + off) % MAX_TASKS;
            if (ready & (1u32 << idx)) != 0 {
                let t = &*task_ptr(idx);
                if t.state == TaskState::Ready && task_allowed_on_hart(t.affinity, hart) {
                    chosen = Some(idx);
                    break;
                }
            }
        }
    }
    if let Some(idx) = chosen {
        let bit = 1u32 << idx;
        READY_MASK.fetch_and(!bit, Ordering::Relaxed);
        for h in 0..MAX_HARTS {
            HART_READY_MASK[h].fetch_and(!bit, Ordering::Relaxed);
        }
        RUNNING_MASK.fetch_or(bit, Ordering::Release);
        (*task_ptr(idx)).state = TaskState::Running;
        HART_CURRENT[hart] = idx;
        HART_USED[hart] = true;
        SCAN_CURSOR = (idx + 1) % MAX_TASKS;
    }
    SCHED_LOCK.release();
    chosen
}

unsafe fn system_quiescent_locked() -> bool {
    for i in 0..MAX_TASKS {
        let s = (*task_ptr(i)).state;
        if s == TaskState::Ready || s == TaskState::Running {
            return false;
        }
    }
    true
}

unsafe fn finish_locked() -> ! {
    let mut blocked = 0usize;
    for i in 0..MAX_TASKS {
        match (*task_ptr(i)).state {
            TaskState::Created
            | TaskState::BlockedSend { .. }
            | TaskState::BlockedRecv { .. }
            | TaskState::BlockedNotify { .. }
            | TaskState::BlockedWait { .. }
            | TaskState::BlockedReply { .. } => blocked += 1,
            _ => {}
        }
    }
    let mut used = 0usize;
    for h in 0..MAX_HARTS {
        if HART_USED[h] {
            used += 1;
        }
    }
    let status = if blocked > 0 {
        1
    } else if STATS_BAD > 0 {
        2
    } else {
        0
    };
    {
        let g = ConsoleGuard::acquire();
        if blocked > 0 {
            g.write_bytes(b"AISTA_DEADLOCK blocked=");
            g.write_dec(blocked as u64);
            g.write_bytes(b" status=1\n");
        } else {
            g.write_bytes(b"AISTA_DONE exited=");
            g.write_dec(STATS_EXITED as u64);
            g.write_bytes(b" faulted=");
            g.write_dec(STATS_FAULTED as u64);
            g.write_bytes(b" killed=");
            g.write_dec(STATS_KILLED as u64);
            g.write_bytes(b" bad=");
            g.write_dec(STATS_BAD as u64);
            g.write_bytes(b" harts_used=");
            g.write_dec(used as u64);
            g.write_bytes(b" status=");
            g.write_dec(status as u64);
            g.write_bytes(b"\n");
        }
    }
    arch::shutdown();
}

unsafe fn load_bootstrap_locked(image: &[u8], arg: usize) -> usize {
    if image.is_empty() {
        panic!("bootstrap image empty");
    }
    let root = create_user_root().expect("bootstrap root");
    let code_pages = (image.len() + PAGE_SIZE - 1) / PAGE_SIZE;
    for pi in 0..code_pages {
        let ppn = alloc_raw_page().expect("bootstrap image memory");
        let pa = page_addr(ppn);
        let start = pi * PAGE_SIZE;
        let end = core::cmp::min(start + PAGE_SIZE, image.len());
        core::ptr::copy_nonoverlapping(image.as_ptr().add(start), pa as *mut u8, end - start);
        map_user(root, CODE_BASE + pi * PAGE_SIZE, pa, PTE_RXU).expect("bootstrap map image");
    }
    for pi in 0..4usize {
        let ppn = alloc_raw_page().expect("bootstrap stack memory");
        map_user(root, STACK_TOP - (pi + 1) * PAGE_SIZE, page_addr(ppn), PTE_RWU)
            .expect("bootstrap map stack");
    }
    fence_i();
    let as_idx = alloc_address_space_object(root).expect("bootstrap AS object");
    install_bootstrap_task(as_idx, CODE_BASE, STACK_TOP).expect("bootstrap TCB");
    (*task_ptr(0)).frame.regs[10] = arg;
    RUNNING_MASK.store(1u32 << 0, Ordering::Release);
    root
}

/// Lock-free / WFI idle loop used when `hart` has no immediate Ready task.
/// Returns the next task selected to run on `hart` (with `KERNEL_RW.read_lock`
/// ALREADY held so the caller can switch `satp`, copy `frame`, and unlock).
unsafe fn idle_until_next_task(hart: usize) -> usize {
    switch_address_space(kernel_root());
    loop {
        service_tlb_pending(hart);
        if HART_READY_MASK[hart].load(Ordering::Acquire) != 0 {
            KERNEL_RW.read_lock(hart);
            if let Some(next) = sched_pick_ready(hart) {
                return next;
            }
            KERNEL_RW.read_unlock(hart);
            continue;
        }
        if READY_MASK.load(Ordering::Acquire) == 0 && RUNNING_MASK.load(Ordering::Acquire) == 0 {
            KERNEL_RW.write_lock(hart);
            if system_quiescent_locked() {
                if objects::external_wake_possible_locked() {
                    objects::handle_external_irq_locked(hart);
                    if READY_MASK.load(Ordering::Acquire) == 0 {
                        // True hardware WFI sleep while waiting for an external
                        // PLIC interrupt (UART RX / VirtIO). Wakes on SEIP/SSIP/STIP.
                        WFI_IDLE_MASK.fetch_or(1usize << hart, Ordering::SeqCst);
                        KERNEL_RW.write_unlock();
                        service_tlb_pending(hart);
                        if READY_MASK.load(Ordering::Acquire) == 0 {
                            arch::wfi();
                        }
                        WFI_IDLE_MASK.fetch_and(!(1usize << hart), Ordering::Release);
                        let sip = arch::read_sip();
                        if sip & (1 << 5) != 0 {
                            arch::arm_timer();
                        }
                        if sip & (1 << 1) != 0 {
                            arch::clear_ssip();
                        }
                        continue;
                    }
                } else {
                    finish_locked();
                }
            }
            KERNEL_RW.write_unlock();
            continue;
        }
        core::hint::spin_loop();
    }
}

unsafe fn start_hart(hart: usize) -> ! {
    let next = idle_until_next_task(hart);
    if let Some(root) = task_root(next) {
        switch_address_space(root);
    }
    let frame = addr_of_mut!((*task_ptr(next)).frame);
    KERNEL_RW.read_unlock(hart);
    arch::enter_first(frame, hart);
}

#[inline]
unsafe fn finish_reschedule_read_locked(frame: *mut TrapFrame, hart: usize) -> *mut TrapFrame {
    if let Some(next) = sched_pick_ready(hart) {
        if let Some(root) = task_root(next) {
            switch_address_space(root);
        }
        *frame = (*task_ptr(next)).frame;
        KERNEL_RW.read_unlock(hart);
        return frame;
    }
    KERNEL_RW.read_unlock(hart);
    let next = idle_until_next_task(hart);
    if let Some(root) = task_root(next) {
        switch_address_space(root);
    }
    *frame = (*task_ptr(next)).frame;
    KERNEL_RW.read_unlock(hart);
    frame
}

#[no_mangle]
extern "C" fn trap_handler(frame: *mut TrapFrame, hart: usize) -> *mut TrapFrame {
    unsafe {
        let scause = (*frame).scause;
        let sstatus = (*frame).sstatus;

        // 1. Lock-free pure observations (`SYS_HARTID`, `SYS_RDTIME`).
        if scause == 8 {
            match (*frame).regs[17] {
                SYS_HARTID => {
                    (*frame).regs[10] = hart;
                    (*frame).sepc = (*frame).sepc.wrapping_add(4);
                    return frame;
                }
                SYS_RDTIME => {
                    (*frame).regs[10] = arch::read_time() as usize;
                    (*frame).sepc = (*frame).sepc.wrapping_add(4);
                    return frame;
                }
                _ => {}
            }
        }

        // 2. Concurrent read-side fastpaths (zero global contention across harts!).
        if sstatus & (1 << 8) == 0 {
            if scause == 8 {
                let n = (*frame).regs[17];
                let is_fast = matches!(
                    n,
                    SYS_LOG
                        | SYS_YIELD
                        | SYS_CALL
                        | SYS_RECV_REPLY
                        | SYS_REPLY
                        | SYS_SEND
                        | SYS_RECV
                        | SYS_NB_RECV
                        | SYS_NOTIFY_SIGNAL
                        | SYS_NOTIFY_WAIT
                        | SYS_NOTIFY_WAIT_MASK
                        | SYS_NOTIFY_POLL
                );
                if is_fast {
                    KERNEL_RW.read_lock(hart);
                    let cur = HART_CURRENT[hart];
                    if cur != NO_TASK && cur < MAX_TASKS && !(*task_ptr(cur)).kill_pending {
                        (*task_ptr(cur)).frame = *frame;
                        let a0 = (*frame).regs[10];
                        let a1 = (*frame).regs[11];
                        let a2 = (*frame).regs[12];
                        let a3 = (*frame).regs[13];

                        // SYS_LOG: copy under read_lock, print outside all kernel locks.
                        if n == SYS_LOG {
                            let mut buf = [0u8; 512];
                            let res = if a1 > 512 {
                                Err(ERR_INVAL)
                            } else if let Some(root) = task_root(cur) {
                                if copy_from_user(root, a0, &mut buf[..a1]).is_ok() {
                                    Ok(a1)
                                } else {
                                    Err(ERR_FAULT)
                                }
                            } else {
                                Err(ERR_FAULT)
                            };
                            match res {
                                Ok(len) => {
                                    (*frame).sepc = (*frame).sepc.wrapping_add(4);
                                    (*frame).regs[10] = 0;
                                    KERNEL_RW.read_unlock(hart);
                                    arch::log(&buf[..len]);
                                    return frame;
                                }
                                Err(e) => {
                                    (*frame).sepc = (*frame).sepc.wrapping_add(4);
                                    (*frame).regs[10] = e as usize;
                                    KERNEL_RW.read_unlock(hart);
                                    return frame;
                                }
                            }
                        }

                        // SYS_YIELD: skip SCHED_LOCK completely when nothing else is ready.
                        if n == SYS_YIELD {
                            let t = &mut *task_ptr(cur);
                            t.frame.sepc = t.frame.sepc.wrapping_add(4);
                            t.frame.regs[10] = 0;
                            if HART_READY_MASK[hart].load(Ordering::Acquire) == 0
                                && task_allowed_on_hart(t.affinity, hart)
                            {
                                *frame = t.frame;
                                KERNEL_RW.read_unlock(hart);
                                return frame;
                            }
                            sched_preempt_current(hart, cur);
                            return finish_reschedule_read_locked(frame, hart);
                        }

                        let outcome = match n {
                            SYS_CALL => fast_sys_call(cur, hart, a0, a1, a2),
                            SYS_RECV_REPLY => fast_sys_recv_reply(cur, hart, a0, a1, a2),
                            SYS_REPLY => fast_sys_reply(cur, hart, a0, a1),
                            SYS_SEND => fast_sys_send(cur, hart, a0, a1),
                            SYS_RECV => fast_sys_recv(cur, hart, a0, a1, false),
                            SYS_NB_RECV => fast_sys_recv(cur, hart, a0, a1, true),
                            SYS_NOTIFY_SIGNAL => fast_sys_notify_signal(cur, hart, a0, a1),
                            SYS_NOTIFY_WAIT => {
                                fast_sys_notify_wait(cur, hart, a0, a1, u64::MAX, 0)
                            }
                            SYS_NOTIFY_WAIT_MASK => {
                                fast_sys_notify_wait(cur, hart, a0, a1, a2 as u64, a3)
                            }
                            SYS_NOTIFY_POLL => {
                                if a3 != 0 {
                                    FastResult::Return(ERR_INVAL)
                                } else {
                                    fast_sys_notify_wait(cur, hart, a0, a1, a2 as u64, 1)
                                }
                            }
                            _ => FastResult::Fallback,
                        };
                        match outcome {
                            FastResult::Return(rc) => {
                                (*frame).sepc = (*frame).sepc.wrapping_add(4);
                                (*frame).regs[10] = rc as usize;
                                KERNEL_RW.read_unlock(hart);
                                return frame;
                            }
                            FastResult::Handoff(next) => {
                                if let Some(root) = task_root(next) {
                                    switch_address_space(root);
                                }
                                *frame = (*task_ptr(next)).frame;
                                KERNEL_RW.read_unlock(hart);
                                return frame;
                            }
                            FastResult::Reschedule => {
                                return finish_reschedule_read_locked(frame, hart);
                            }
                            FastResult::Fallback => {
                                KERNEL_RW.read_unlock(hart);
                            }
                        }
                    } else {
                        KERNEL_RW.read_unlock(hart);
                    }
                }
            } else if scause & (1usize << 63) != 0 {
                let code = scause & 0xff;
                if code == 5 || code == 1 {
                    KERNEL_RW.read_lock(hart);
                    let cur = HART_CURRENT[hart];
                    if cur != NO_TASK && cur < MAX_TASKS && !(*task_ptr(cur)).kill_pending {
                        (*task_ptr(cur)).frame = *frame;
                        if code == 5 {
                            arch::arm_timer();
                        } else {
                            arch::clear_ssip();
                            service_tlb_pending(hart);
                        }
                        let must_leave = !task_allowed_on_hart((*task_ptr(cur)).affinity, hart);
                        if !must_leave && HART_READY_MASK[hart].load(Ordering::Acquire) == 0 {
                            KERNEL_RW.read_unlock(hart);
                            return frame;
                        }
                        sched_preempt_current(hart, cur);
                        return finish_reschedule_read_locked(frame, hart);
                    }
                    KERNEL_RW.read_unlock(hart);
                }
            }
        }

        // 3. Exclusive write-lock slowpath (lifecycle, memory, cap mutation, IRQ, fault, kill).
        KERNEL_RW.write_lock(hart);
        let incoming = *frame;
        if incoming.sstatus & (1 << 8) != 0 {
            {
                let g = ConsoleGuard::acquire();
                g.write_bytes(b"aista: KERNEL PANIC S-mode exception cause=");
                g.write_dec(incoming.scause as u64);
                g.write_bytes(b" sepc=");
                g.write_hex(incoming.sepc as u64);
                g.write_bytes(b"\n");
            }
            arch::shutdown();
        }
        let cur = HART_CURRENT[hart];
        if cur == NO_TASK || cur >= MAX_TASKS {
            arch::log(b"aista: KERNEL PANIC trap without current task\n");
            arch::shutdown();
        }
        (*task_ptr(cur)).frame = incoming;

        if (*task_ptr(cur)).kill_pending {
            {
                let g = ConsoleGuard::acquire();
                g.write_bytes(b"aista: kill task=");
                g.write_dec(cur as u64);
                g.write_bytes(b"\n");
            }
            (*task_ptr(cur)).kill_pending = false;
            finish_task_locked(cur, status_killed(), FinishKind::Killed);
        } else if incoming.scause & (1usize << 63) != 0 {
            let code = incoming.scause & 0xff;
            match code {
                5 => {
                    arch::arm_timer();
                    if (*task_ptr(cur)).state == TaskState::Running {
                        sched_preempt_current(hart, cur);
                    }
                }
                1 => {
                    arch::clear_ssip();
                    if (*task_ptr(cur)).state == TaskState::Running {
                        sched_preempt_current(hart, cur);
                    }
                }
                9 => {
                    handle_external_irq_locked(hart);
                }
                _ => {
                    let g = ConsoleGuard::acquire();
                    g.write_bytes(b"aista: unhandled interrupt code=");
                    g.write_dec(code as u64);
                    g.write_bytes(b"\n");
                }
            }
        } else if incoming.scause == 8 {
            let result = sys_dispatch(
                cur,
                hart,
                incoming.regs[17],
                incoming.regs[10],
                incoming.regs[11],
                incoming.regs[12],
                incoming.regs[13],
                incoming.regs[14],
            );
            let state = (*task_ptr(cur)).state;
            if state != TaskState::Unused && state != TaskState::Dead {
                let t = &mut *task_ptr(cur);
                t.frame.sepc = incoming.sepc.wrapping_add(4);
                if state == TaskState::Running {
                    t.frame.regs[10] = result as usize;
                } else if state == TaskState::Ready {
                    t.frame.regs[10] = result as usize;
                    sched_park_current(hart, cur);
                } else {
                    sched_park_current(hart, cur);
                }
            }
        } else {
            {
                let g = ConsoleGuard::acquire();
                g.write_bytes(b"aista: fault task=");
                g.write_dec(cur as u64);
                g.write_bytes(b" cause=");
                g.write_dec(incoming.scause as u64);
                g.write_bytes(b" stval=");
                g.write_hex(incoming.stval as u64);
                g.write_bytes(b" sepc=");
                g.write_hex(incoming.sepc as u64);
                g.write_bytes(b"\n");
            }
            finish_task_locked(cur, status_fault(incoming.scause), FinishKind::Faulted);
        }

        let still = HART_CURRENT[hart];
        if still != NO_TASK && still < MAX_TASKS && (*task_ptr(still)).state == TaskState::Running {
            *frame = (*task_ptr(still)).frame;
            KERNEL_RW.write_unlock();
            return frame;
        }
        if let Some(next) = sched_pick_ready(hart) {
            if let Some(root) = task_root(next) {
                switch_address_space(root);
            }
            *frame = (*task_ptr(next)).frame;
            KERNEL_RW.write_unlock();
            return frame;
        }
        KERNEL_RW.write_unlock();
        let next = idle_until_next_task(hart);
        if let Some(root) = task_root(next) {
            switch_address_space(root);
        }
        *frame = (*task_ptr(next)).frame;
        KERNEL_RW.read_unlock(hart);
        frame
    }
}

#[no_mangle]
extern "C" fn secondary_main(hartid: usize) -> ! {
    if hartid >= MAX_HARTS || hartid == BOOT_HART.load(Ordering::Acquire) {
        loop {
            arch::wfi();
        }
    }
    arch::init_hart_trap(hartid);
    ONLINE_MASK.fetch_or(1usize << hartid, Ordering::AcqRel);
    ONLINE_COUNT.fetch_add(1, Ordering::AcqRel);
    arch::arm_timer();
    while !BOOT_RELEASE.load(Ordering::Acquire) {
        core::hint::spin_loop();
    }
    unsafe { start_hart(hartid) }
}

#[no_mangle]
pub extern "C" fn kmain(boot_hart: usize) -> ! {
    unsafe {
        arch::init_hart_trap(boot_hart);
        BOOT_HART.store(boot_hart, Ordering::Release);
        KERNEL_RW.write_lock(boot_hart);
        let root = load_bootstrap_locked(INIT_IMAGE, boot_hart);
        HART_CURRENT[boot_hart] = 0;
        ONLINE_MASK.store(1usize << boot_hart, Ordering::Release);
        ONLINE_COUNT.store(1, Ordering::Release);
        arch::log(b"aistaCore: microkernel mechanisms only (SMP)\n");
        let mut expected = 1usize;
        let entry = arch::secondary_entry as *const () as usize;
        for h in 0..MAX_HARTS {
            if h == boot_hart {
                continue;
            }
            let rc = arch::hart_start(h, entry, boot_hart);
            if rc == 0 {
                expected += 1;
            }
        }
        while ONLINE_COUNT.load(Ordering::Acquire) < expected {
            core::hint::spin_loop();
        }
        let online = ONLINE_COUNT.load(Ordering::Acquire);
        {
            let g = ConsoleGuard::acquire();
            g.write_bytes(b"aista: harts online=");
            g.write_dec(online as u64);
            g.write_bytes(b"\n");
        }
        HART_USED[boot_hart] = true;
        arch::arm_timer();
        switch_address_space(root);
        BOOT_RELEASE.store(true, Ordering::Release);
        let frame = addr_of!((*task_ptr(0)).frame);
        KERNEL_RW.write_unlock();
        arch::enter_first(frame, boot_hart)
    }
}
