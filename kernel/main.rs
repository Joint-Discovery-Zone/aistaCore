//! aistaCore: a small preemptive RV64 microkernel for QEMU `virt`.
//!
//! The kernel contains only mechanisms that cannot live safely in user mode:
//! privileged boot/SMP entry, S-mode trap vectors, page-table and physical
//! frame management, address-space switching, preemptive scheduling, task
//! lifecycle, and capability-mediated kernel objects (endpoints, notifications,
//! IRQs and TCBs). All loading, policy, drivers, layouts and services live in
//! U-mode tasks. There is no in-kernel file system, program loader, console
//! server, heap allocator, TCP/IP stack or POSIX layer.
//!
//! SMP: every hart has its own trap stack, sscratch, timer and current-task
//! slot. A single coarse-grain spinlock serializes kernel state and is released
//! while U-mode runs. The lock is deliberately conservative: it is a
//! correctness mechanism for this small kernel, not a performance claim.
//! Pure observations (`SYS_HARTID`/`SYS_RDTIME`) bypass this lock. All shared
//! object operations, including IPC/RPC, remain serialized by it.
#![no_std]
#![no_main]
#![allow(static_mut_refs)]

mod memory;
mod objects;

use aista_abi::*;
use core::arch::{asm, global_asm};
use core::panic::PanicInfo;
use core::ptr::{addr_of, addr_of_mut};
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use memory::*;
use objects::*;

pub(crate) const MAX_HARTS: usize = 4;
/// Per-hart kernel trap stack. Must stay in sync with the assembly below.
const HART_STACK_SIZE: usize = 16384;
pub(crate) const NO_TASK: usize = usize::MAX;
const _: () = assert!(HART_STACK_SIZE == 16384);
const _: () = assert!(MAX_HARTS == 4);

/// Preemption interval in RISC-V timebase ticks. QEMU virt runs at 10 MHz, so
/// 100_000 ticks is 10 ms. A timer interrupt makes a running U-mode task Ready.
const TIMER_INTERVAL: u64 = 100_000;

struct SpinLock {
    locked: AtomicBool,
}
impl SpinLock {
    const fn new() -> Self {
        Self { locked: AtomicBool::new(false) }
    }
    #[inline]
    fn acquire(&self) {
        loop {
            if self.locked.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok() {
                return;
            }
            while self.locked.load(Ordering::Relaxed) {
                core::hint::spin_loop();
            }
        }
    }
    #[inline]
    fn try_acquire(&self) -> bool {
        self.locked
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
    }
    #[inline]
    fn release(&self) {
        self.locked.store(false, Ordering::Release);
    }
}

static KERNEL_LOCK: SpinLock = SpinLock::new();
/// Coarse SMP TLB shootdown. The kernel lock holder publishes a new
/// generation; every other online hart must fault into or poll the kernel,
/// execute a local sfence.vma, and acknowledge that generation before the
/// requester may recycle a page or continue a permission downgrade.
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

#[inline]
pub(crate) fn current_hart() -> usize {
    let hart: usize;
    unsafe { asm!("mv {}, tp", out(reg) hart, options(nostack, nomem)) };
    hart
}

/// Acquire the kernel lock while remaining responsive to shootdown requests.
/// S-mode interrupts are disabled in the trap handler, so an idle or waiting
/// hart cannot rely on a software interrupt alone.
fn lock_kernel(hart: usize) {
    loop {
        service_tlb_pending(hart);
        if KERNEL_LOCK.try_acquire() {
            return;
        }
        while KERNEL_LOCK.locked.load(Ordering::Relaxed) {
            service_tlb_pending(hart);
            core::hint::spin_loop();
        }
    }
}

/// Perform a synchronous global TLB invalidation request. Must be called with
/// KERNEL_LOCK held. Every online hart acknowledges only after its local
/// sfence.vma, so returning gives the caller a completion barrier.
pub(crate) fn tlb_shootdown_locked(hart: usize) {
    flush_local_tlb();
    let generation = TLB_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    TLB_ACK[hart].store(generation, Ordering::Release);
    let online = ONLINE_MASK.load(Ordering::Acquire);
    for remote in 0..MAX_HARTS {
        if remote != hart && (online & (1usize << remote)) != 0 {
            send_ipi(remote);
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

#[derive(Clone, Copy)]
#[repr(C, align(16384))]
struct HartStack([u8; HART_STACK_SIZE]);
#[repr(C, align(16384))]
struct HartStackSet([HartStack; MAX_HARTS]);
#[no_mangle]
static mut HART_STACKS: HartStackSet = HartStackSet([HartStack([0; HART_STACK_SIZE]); MAX_HARTS]);

pub(crate) static mut HART_CURRENT: [usize; MAX_HARTS] = [NO_TASK; MAX_HARTS];
pub(crate) static mut HART_USED: [bool; MAX_HARTS] = [false; MAX_HARTS];
static mut SCAN_CURSOR: usize = 0;

fn hart_stack_top(hart: usize) -> usize {
    addr_of_mut!(HART_STACKS) as *mut HartStackSet as usize + (hart + 1) * HART_STACK_SIZE
}

static INIT_IMAGE: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/init.bin"));

global_asm!(
    r#"
.section .text.init, "ax"
.balign 4
.globl _start
_start:
    li t0, 4
    bgeu a0, t0, 9f
    la sp, HART_STACKS
    slli t0, a0, 14
    add sp, sp, t0
    li t0, 16384
    add sp, sp, t0
    la t0, __bss_start
    la t1, __bss_end
1:
    bgeu t0, t1, 2f
    sd zero, 0(t0)
    addi t0, t0, 8
    j 1b
2:
    mv tp, a0
    call kmain
3:
    j 3b
9:
    j 9b

.section .text.trap, "ax"
.balign 4
.globl secondary_entry
secondary_entry:
    li t0, 4
    bgeu a0, t0, 9f
    la sp, HART_STACKS
    slli t0, a0, 14
    add sp, sp, t0
    li t0, 16384
    add sp, sp, t0
    call secondary_main
1:
    j 1b
9:
    j 9b

.balign 4
.globl trap_vector
trap_vector:
    csrrw sp, sscratch, sp
    addi sp, sp, -288
    sd zero, 0(sp)
    sd ra, 8(sp)
    sd gp, 24(sp)
    sd tp, 32(sp)
    sd t0, 40(sp)
    sd t1, 48(sp)
    sd t2, 56(sp)
    sd s0, 64(sp)
    sd s1, 72(sp)
    sd a0, 80(sp)
    sd a1, 88(sp)
    sd a2, 96(sp)
    sd a3, 104(sp)
    sd a4, 112(sp)
    sd a5, 120(sp)
    sd a6, 128(sp)
    sd a7, 136(sp)
    sd s2, 144(sp)
    sd s3, 152(sp)
    sd s4, 160(sp)
    sd s5, 168(sp)
    sd s6, 176(sp)
    sd s7, 184(sp)
    sd s8, 192(sp)
    sd s9, 200(sp)
    sd s10, 208(sp)
    sd s11, 216(sp)
    sd t3, 224(sp)
    sd t4, 232(sp)
    sd t5, 240(sp)
    sd t6, 248(sp)
    csrr t0, sscratch
    sd t0, 16(sp)
    la t0, HART_STACKS
    sub t1, sp, t0
    srli t1, t1, 14
    mv tp, t1
    slli t2, t1, 14
    la t0, HART_STACKS
    add t0, t0, t2
    li t2, 16384
    add t0, t0, t2
    csrw sscratch, t0
    csrr t0, sepc
    sd t0, 256(sp)
    csrr t0, sstatus
    sd t0, 264(sp)
    csrr t0, scause
    sd t0, 272(sp)
    csrr t0, stval
    sd t0, 280(sp)
    mv a0, sp
    mv a1, tp
    call trap_handler

.globl trap_restore
trap_restore:
    mv sp, a0
    ld t0, 256(sp)
    csrw sepc, t0
    // Return to U-mode: SIE=0, SPIE=1, SPP=0, SUM=0.
    li t0, 0x20
    csrw sstatus, t0
    ld t0, 16(sp)
    csrw sscratch, t0
    ld ra, 8(sp)
    ld gp, 24(sp)
    ld tp, 32(sp)
    ld t0, 40(sp)
    ld t1, 48(sp)
    ld t2, 56(sp)
    ld s0, 64(sp)
    ld s1, 72(sp)
    ld a0, 80(sp)
    ld a1, 88(sp)
    ld a2, 96(sp)
    ld a3, 104(sp)
    ld a4, 112(sp)
    ld a5, 120(sp)
    ld a6, 128(sp)
    ld a7, 136(sp)
    ld s2, 144(sp)
    ld s3, 152(sp)
    ld s4, 160(sp)
    ld s5, 168(sp)
    ld s6, 176(sp)
    ld s7, 184(sp)
    ld s8, 192(sp)
    ld s9, 200(sp)
    ld s10, 208(sp)
    ld s11, 216(sp)
    ld t3, 224(sp)
    ld t4, 232(sp)
    ld t5, 240(sp)
    ld t6, 248(sp)
    addi sp, sp, 288
    csrrw sp, sscratch, sp
    fence.i
    sret

.globl enter_first
enter_first:
    # a0 = pointer to the selected task frame, a1 = target hart index.
    la t0, HART_STACKS
    addi t1, a1, 1
    slli t1, t1, 14
    add t0, t0, t1
    addi sp, t0, -288
    li t1, 36
    mv t2, sp
1:
    ld t3, 0(a0)
    sd t3, 0(t2)
    addi a0, a0, 8
    addi t2, t2, 8
    addi t1, t1, -1
    bnez t1, 1b
    mv a0, sp
    j trap_restore
"#
);

extern "C" {
    fn trap_vector();
    fn secondary_entry();
    fn enter_first(frame: *const TrapFrame, hart: usize) -> !;
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    log(b"aista: KERNEL PANIC ");
    if let Some(message) = info.message().as_str() {
        log(message.as_bytes());
    }
    if let Some(location) = info.location() {
        log(b" at line ");
        log_dec(location.line() as u64);
    }
    log(b"\n");
    shutdown();
}

#[inline(never)]
fn sbi_call(eid: usize, fid: usize, arg0: usize, arg1: usize, arg2: usize) -> isize {
    let a0 = arg0;
    let a1 = arg1;
    let a0_out: usize;
    let a1_out: usize;
    unsafe {
        asm!(
            "ecall",
            in("a7") eid,
            in("a6") fid,
            in("a2") arg2,
            inlateout("a0") a0 => a0_out,
            inlateout("a1") a1 => a1_out,
            options(nostack)
        );
    }
    if (a0_out as isize) == 0 { a1_out as isize } else { a0_out as isize }
}

fn putchar(c: u8) {
    let _ = sbi_call(1, 0, c as usize, 0, 0);
}
fn log(bytes: &[u8]) {
    for &b in bytes {
        putchar(b);
    }
}
fn log_dec(mut value: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    log(&buf[i..]);
}
fn log_hex(value: u64) {
    log(b"0x");
    let mut started = false;
    let mut shift = 60i32;
    loop {
        let nibble = ((value >> shift) & 0xf) as u8;
        if nibble != 0 || started || shift == 0 {
            started = true;
            putchar(if nibble < 10 { b'0' + nibble } else { b'a' + nibble - 10 });
        }
        if shift == 0 {
            break;
        }
        shift -= 4;
    }
}
fn shutdown() -> ! {
    let _ = sbi_call(0x5352_5354, 0, 0, 0, 0);
    let _ = sbi_call(8, 0, 0, 0, 0);
    loop {
        unsafe { asm!("wfi") };
    }
}
fn arm_timer() {
    let deadline = read_time().wrapping_add(TIMER_INTERVAL);
    let _ = sbi_call(0x5449_4D45, 0, deadline as usize, 0, 0);
}
pub(crate) fn send_ipi(hart: usize) {
    if hart < MAX_HARTS {
        let _ = sbi_call(0x7350_4949, 0, 1usize << hart, 0, 0);
    }
}

fn init_hart_trap(hart: usize) {
    unsafe {
        asm!("csrw stvec, {}", in(reg) trap_vector as *const () as usize);
        asm!("csrw sscratch, {}", in(reg) hart_stack_top(hart));
        // SSIE, STIE, SEIE; SIE itself is clear while in S-mode.
        asm!("csrw sie, {}", in(reg) 0x222usize);
    }
}

// ---------------------------------------------------------------------------
// Scheduler state (all under KERNEL_LOCK).
// ---------------------------------------------------------------------------

/// Scheduling policy is deliberately separate from eligibility and context
/// switching. SYS_SCHED_POLICY may switch between these mechanisms at runtime.
pub(crate) const SCHED_ROUND_ROBIN: usize = 0;
pub(crate) const SCHED_FIXED_PRIORITY: usize = 1;
pub(crate) static SCHEDULER_POLICY: AtomicUsize = AtomicUsize::new(SCHED_ROUND_ROBIN);

unsafe fn pick_ready_locked(hart: usize) -> Option<usize> {
    let policy = SCHEDULER_POLICY.load(Ordering::Relaxed);
    let mut chosen = None;
    if policy == SCHED_FIXED_PRIORITY {
        let mut best_priority = 0u8;
        for off in 0..MAX_TASKS {
            let idx = (SCAN_CURSOR + off) % MAX_TASKS;
            let t = &*task_ptr(idx);
            if t.state == TaskState::Ready && (chosen.is_none() || t.priority > best_priority) {
                chosen = Some(idx);
                best_priority = t.priority;
            }
        }
    } else {
        for off in 0..MAX_TASKS {
            let idx = (SCAN_CURSOR + off) % MAX_TASKS;
            if (*task_ptr(idx)).state == TaskState::Ready {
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
            | TaskState::BlockedWait { .. } => blocked += 1,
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
    if blocked > 0 {
        log(b"AISTA_DEADLOCK blocked=");
        log_dec(blocked as u64);
        log(b" status=1\n");
    } else {
        log(b"AISTA_DONE exited=");
        log_dec(STATS_EXITED as u64);
        log(b" faulted=");
        log_dec(STATS_FAULTED as u64);
        log(b" killed=");
        log_dec(STATS_KILLED as u64);
        log(b" bad=");
        log_dec(STATS_BAD as u64);
        log(b" harts_used=");
        log_dec(used as u64);
        log(b" status=");
        log_dec(status as u64);
        log(b"\n");
    }
    shutdown();
}

pub(crate) unsafe fn as_busy_other_hart(as_idx: usize, cur_hart: usize, cur_task: usize) -> Option<usize> {
    for h in 0..MAX_HARTS {
        if h == cur_hart {
            continue;
        }
        let t = HART_CURRENT[h];
        if t == NO_TASK || t == cur_task || t >= MAX_TASKS {
            continue;
        }
        let task = &*task_ptr(t);
        if task.state == TaskState::Running && task.as_idx == as_idx as u16 {
            return Some(h);
        }
    }
    None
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
    lock_kernel(hart);
    loop {
        if let Some(next) = pick_ready_locked(hart) {
            if let Some(root) = task_root(next) {
                switch_address_space(root);
            }
            let frame = addr_of_mut!((*task_ptr(next)).frame);
            KERNEL_LOCK.release();
            enter_first(frame, hart);
        }
        if system_quiescent_locked() {
            finish_locked();
        }
        if !on_idle_root {
            // satp must never retain a root that another hart may free after
            // this hart drops the lock, so idle harts park on the kernel root.
            switch_address_space(kernel_root());
            on_idle_root = true;
        }
        KERNEL_LOCK.release();
        core::hint::spin_loop();
        lock_kernel(hart);
    }
}

#[no_mangle]
extern "C" fn trap_handler(frame: *mut TrapFrame, hart: usize) -> *mut TrapFrame {
    unsafe {
        // Pure observations of the calling hart or monotonic timebase touch
        // no shared kernel object. Complete these two ecalls directly from
        // U-mode without taking the global object lock. Other interrupts
        // (including timer/IPI kill points) are still delivered normally.
        if (*frame).scause == 8 {
            match (*frame).regs[17] {
                SYS_HARTID => {
                    (*frame).regs[10] = hart;
                    (*frame).sepc = (*frame).sepc.wrapping_add(4);
                    return frame;
                }
                SYS_RDTIME => {
                    (*frame).regs[10] = crate::memory::read_time() as usize;
                    (*frame).sepc = (*frame).sepc.wrapping_add(4);
                    return frame;
                }
                _ => {}
            }
        }
        lock_kernel(hart);
        let incoming = *frame;
        if incoming.sstatus & (1 << 8) != 0 {
            log(b"aista: KERNEL PANIC S-mode exception cause=");
            log_dec(incoming.scause as u64);
            log(b" sepc=");
            log_hex(incoming.sepc as u64);
            log(b"\n");
            shutdown();
        }
        let cur = HART_CURRENT[hart];
        if cur == NO_TASK || cur >= MAX_TASKS {
            log(b"aista: KERNEL PANIC trap without current task\n");
            shutdown();
        }
        (*task_ptr(cur)).frame = incoming;

        if (*task_ptr(cur)).kill_pending {
            log(b"aista: kill task=");
            log_dec(cur as u64);
            log(b"\n");
            (*task_ptr(cur)).kill_pending = false;
            finish_task_locked(cur, status_killed(), FinishKind::Killed);
            if HART_CURRENT[hart] == cur {
                HART_CURRENT[hart] = NO_TASK;
            }
        } else if incoming.scause & (1usize << 63) != 0 {
            let code = incoming.scause & 0xff;
            match code {
                5 => {
                    // S-mode timer: rearm, preempt the running task round-robin.
                    arm_timer();
                    if (*task_ptr(cur)).state == TaskState::Running {
                        (*task_ptr(cur)).state = TaskState::Ready;
                    }
                    if HART_CURRENT[hart] == cur {
                        HART_CURRENT[hart] = NO_TASK;
                    }
                }
                1 => {
                    // S-mode software interrupt: stop/kick point, yield current.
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
                    log(b"aista: unhandled interrupt code=");
                    log_dec(code as u64);
                    log(b"\n");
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
                    // YIELD marks the task Ready immediately; unlike blocking
                    // calls there is no wake-up path that writes its return
                    // value, so write it before handing the frame back later.
                    t.frame.regs[10] = result as usize;
                    if HART_CURRENT[hart] == cur { HART_CURRENT[hart] = NO_TASK; }
                } else if HART_CURRENT[hart] == cur {
                    // Blocking/yielding syscall: resume after ecall on wake.
                    HART_CURRENT[hart] = NO_TASK;
                }
            }
        } else {
            log(b"aista: fault task=");
            log_dec(cur as u64);
            log(b" cause=");
            log_dec(incoming.scause as u64);
            log(b" stval=");
            log_hex(incoming.stval as u64);
            log(b" sepc=");
            log_hex(incoming.sepc as u64);
            log(b"\n");
            finish_task_locked(cur, status_fault(incoming.scause), FinishKind::Faulted);
            if HART_CURRENT[hart] == cur {
                HART_CURRENT[hart] = NO_TASK;
            }
        }

        let still = HART_CURRENT[hart];
        if still != NO_TASK && still < MAX_TASKS && (*task_ptr(still)).state == TaskState::Running {
            *frame = (*task_ptr(still)).frame;
            KERNEL_LOCK.release();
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
                KERNEL_LOCK.release();
                return frame;
            }
            if system_quiescent_locked() {
                // A driver blocked on its IRQ notification is asleep, not
                // deadlocked. The idle hart services its own PLIC context
                // until a delegated device interrupt wakes that waiter.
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
            KERNEL_LOCK.release();
            core::hint::spin_loop();
            lock_kernel(hart);
        }
    }
}

#[no_mangle]
extern "C" fn secondary_main(hartid: usize) -> ! {
    if hartid >= MAX_HARTS || hartid == BOOT_HART.load(Ordering::Acquire) {
        loop {
            unsafe { asm!("wfi") };
        }
    }
    init_hart_trap(hartid);
    ONLINE_MASK.fetch_or(1usize << hartid, Ordering::AcqRel);
    ONLINE_COUNT.fetch_add(1, Ordering::AcqRel);
    arm_timer();
    while !BOOT_RELEASE.load(Ordering::Acquire) {
        core::hint::spin_loop();
    }
    unsafe { start_hart(hartid) }
}

#[no_mangle]
pub extern "C" fn kmain(boot_hart: usize) -> ! {
    unsafe {
        // OpenSBI may enter the kernel on any physical hart. Keep that hart as
        // the bootstrap hart and only start the remaining harts via HSM.
        init_hart_trap(boot_hart);
        BOOT_HART.store(boot_hart, Ordering::Release);
        KERNEL_LOCK.acquire();
        let root = load_bootstrap_locked(INIT_IMAGE, boot_hart);
        HART_CURRENT[boot_hart] = 0;
        ONLINE_MASK.store(1usize << boot_hart, Ordering::Release);
        ONLINE_COUNT.store(1, Ordering::Release);
        log(b"aistaCore: microkernel mechanisms only (SMP)\n");
        let mut expected = 1usize;
        let entry = secondary_entry as *const () as usize;
        for h in 0..MAX_HARTS {
            if h == boot_hart {
                continue;
            }
            // SBI HSM start returns zero only when a physical hart exists and
            // was accepted; absent harts are reported as errors and skipped.
            let rc = sbi_call(0x4853_4D, 0, h, entry, boot_hart);
            if rc == 0 {
                expected += 1;
            }
        }
        while ONLINE_COUNT.load(Ordering::Acquire) < expected {
            core::hint::spin_loop();
        }
        let online = ONLINE_COUNT.load(Ordering::Acquire);
        log(b"aista: harts online=");
        log_dec(online as u64);
        log(b"\n");
        HART_USED[boot_hart] = true;
        arm_timer();
        switch_address_space(root);
        BOOT_RELEASE.store(true, Ordering::Release);
        let frame = addr_of!((*task_ptr(0)).frame);
        KERNEL_LOCK.release();
        enter_first(frame, boot_hart)
    }
}
