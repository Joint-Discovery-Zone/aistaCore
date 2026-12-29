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
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use memory::*;
use objects::*;
use sync::PerHartRwLock;

pub(crate) const NO_TASK: usize = usize::MAX;

pub(crate) static KERNEL_RW: PerHartRwLock = PerHartRwLock::new();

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
/// exclusive `KERNEL_RW` write lock held. Every online hart acknowledges only
/// after its local `sfence.vma`, providing a completion barrier before any
/// page reclamation or permission downgrade returns.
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
// Scheduler state.
// ---------------------------------------------------------------------------

pub(crate) const SCHED_ROUND_ROBIN: usize = 0;
pub(crate) const SCHED_FIXED_PRIORITY: usize = 1;
pub(crate) static SCHEDULER_POLICY: AtomicUsize = AtomicUsize::new(SCHED_ROUND_ROBIN);

#[inline]
fn task_allowed_on_hart(affinity: u8, hart: usize) -> bool {
    affinity == 0 || (affinity & (1u8 << hart)) != 0
}

unsafe fn pick_ready_locked(hart: usize) -> Option<usize> {
    let policy = SCHEDULER_POLICY.load(Ordering::Relaxed);
    let mut chosen = None;
    if policy == SCHED_FIXED_PRIORITY {
        let mut best_priority = 0u8;
        for off in 0..MAX_TASKS {
            let idx = (SCAN_CURSOR + off) % MAX_TASKS;
            let t = &*task_ptr(idx);
            if t.state == TaskState::Ready
                && task_allowed_on_hart(t.affinity, hart)
                && (chosen.is_none() || t.priority > best_priority)
            {
                chosen = Some(idx);
                best_priority = t.priority;
            }
        }
    } else {
        for off in 0..MAX_TASKS {
            let idx = (SCAN_CURSOR + off) % MAX_TASKS;
            let t = &*task_ptr(idx);
            if t.state == TaskState::Ready && task_allowed_on_hart(t.affinity, hart) {
                chosen = Some(idx);
                break;
            }
        }
    }
    if let Some(idx) = chosen {
        (*task_ptr(idx)).state = TaskState::Running;
        HART_CURRENT[hart] = idx;
        HART_USED[hart] = true;
        SCAN_CURSOR = (idx + 1) % MAX_TASKS;
        return Some(idx);
    }
    None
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
    root
}

unsafe fn start_hart(hart: usize) -> ! {
    let mut on_idle_root = false;
    KERNEL_RW.write_lock(hart);
    loop {
        if let Some(next) = pick_ready_locked(hart) {
            if let Some(root) = task_root(next) {
                switch_address_space(root);
            }
            let frame = addr_of_mut!((*task_ptr(next)).frame);
            KERNEL_RW.write_unlock();
            arch::enter_first(frame, hart);
        }
        if system_quiescent_locked() {
            if objects::external_wake_possible_locked() {
                objects::handle_external_irq_locked(hart);
            } else {
                finish_locked();
            }
        }
        if !on_idle_root {
            switch_address_space(kernel_root());
            on_idle_root = true;
        }
        KERNEL_RW.write_unlock();
        core::hint::spin_loop();
        KERNEL_RW.write_lock(hart);
    }
}

#[no_mangle]
extern "C" fn trap_handler(frame: *mut TrapFrame, hart: usize) -> *mut TrapFrame {
    unsafe {
        // Pure observations of the calling hart or monotonic timebase touch
        // no shared kernel object. Complete directly without taking any lock.
        if (*frame).scause == 8 {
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
            if HART_CURRENT[hart] == cur {
                HART_CURRENT[hart] = NO_TASK;
            }
        } else if incoming.scause & (1usize << 63) != 0 {
            let code = incoming.scause & 0xff;
            match code {
                5 => {
                    arch::arm_timer();
                    if (*task_ptr(cur)).state == TaskState::Running {
                        (*task_ptr(cur)).state = TaskState::Ready;
                    }
                    if HART_CURRENT[hart] == cur {
                        HART_CURRENT[hart] = NO_TASK;
                    }
                }
                1 => {
                    arch::clear_ssip();
                    if (*task_ptr(cur)).state == TaskState::Running {
                        (*task_ptr(cur)).state = TaskState::Ready;
                    }
                    if HART_CURRENT[hart] == cur {
                        HART_CURRENT[hart] = NO_TASK;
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
                    if HART_CURRENT[hart] == cur {
                        HART_CURRENT[hart] = NO_TASK;
                    }
                } else if HART_CURRENT[hart] == cur {
                    HART_CURRENT[hart] = NO_TASK;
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
            if HART_CURRENT[hart] == cur {
                HART_CURRENT[hart] = NO_TASK;
            }
        }

        let still = HART_CURRENT[hart];
        if still != NO_TASK && still < MAX_TASKS && (*task_ptr(still)).state == TaskState::Running {
            *frame = (*task_ptr(still)).frame;
            KERNEL_RW.write_unlock();
            return frame;
        }
        HART_CURRENT[hart] = NO_TASK;

        let mut on_idle_root = false;
        loop {
            if let Some(next) = pick_ready_locked(hart) {
                if let Some(root) = task_root(next) {
                    switch_address_space(root);
                }
                *frame = (*task_ptr(next)).frame;
                KERNEL_RW.write_unlock();
                return frame;
            }
            if system_quiescent_locked() {
                if objects::external_wake_possible_locked() {
                    objects::handle_external_irq_locked(hart);
                } else {
                    finish_locked();
                }
            }
            if !on_idle_root {
                switch_address_space(kernel_root());
                on_idle_root = true;
            }
            KERNEL_RW.write_unlock();
            core::hint::spin_loop();
            KERNEL_RW.write_lock(hart);
        }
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
