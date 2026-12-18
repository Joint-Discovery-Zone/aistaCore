//! aistaCore: a small RV64 microkernel that actually boots in QEMU `virt`.
//!
//! Design in one paragraph: S-mode owns physical memory, page tables, traps,
//! task contexts and endpoint buffers. U-mode tasks reach the kernel only via
//! `ecall`; their addresses are translated and rights-checked in software,
//! then data is copied through a kernel buffer. Each task has a private Sv39
//! address space with an S-only identity map for the kernel and a U-only view
//! of its own RX image and RW stack. Scheduling is cooperative: `yield`, send
//! blocking, receive blocking and exit are the scheduling points.
//!
//! SMP: the boot hart starts secondary harts through SBI HSM. Each hart has
//! its own trap stack, `sscratch` and current-task slot. Kernel state is
//! protected by one coarse-grained spinlock, which is released while a task
//! runs in U-mode, so user tasks can execute on different harts in parallel.
//!
//! This is a bounded educational/prototype kernel, not POSIX/Linux compatible.
#![no_std]
#![no_main]
#![allow(static_mut_refs)]

use core::arch::{asm, global_asm};
use core::panic::PanicInfo;
use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use aista_abi::*;

const PAGE_SIZE: usize = 4096;
const MAX_TASKS: usize = 4;
const MAX_ENDPOINTS: usize = 8;
const CAPS_PER_TASK: usize = 8;
const ARENA_PAGES: usize = 128;
const CODE_PAGES: usize = 4;
const STACK_PAGES: usize = 4;
/// Maximum physical hart ids supported (hart index == physical hart id).
const MAX_HARTS: usize = 4;
/// Per-hart kernel trap stack. Must stay in sync with the assembly below.
const HART_STACK_SIZE: usize = 16384;
const NO_TASK: usize = usize::MAX;
const _: () = assert!(HART_STACK_SIZE == 16384);
const _: () = assert!(MAX_HARTS == 4);

const RAM_BASE: usize = 0x8000_0000;
/// Sv39 level-2 leaf: identity-map 1 GiB of RAM to S-mode only (U=0, A/D set).
const RAM_IDENTITY_PTE: u64 = (((RAM_BASE >> 12) as u64) << 10) | 0xcf;
const PTE_V: u64 = 1 << 0;
const PTE_R: u64 = 1 << 1;
const PTE_W: u64 = 1 << 2;
const PTE_X: u64 = 1 << 3;
const PTE_U: u64 = 1 << 4;
const PTE_RXU: u64 = PTE_V | PTE_R | PTE_X | PTE_U | (1 << 6) | (1 << 7);
const PTE_RWU: u64 = PTE_V | PTE_R | PTE_W | PTE_U | (1 << 6) | (1 << 7);

#[repr(C)]
#[derive(Clone, Copy)]
struct TrapFrame {
    /// x0..x31; x0 is a placeholder. x2 is user sp, x10..x17 are a0..a7.
    regs: [usize; 32],
    sepc: usize,
    sstatus: usize,
    scause: usize,
    stval: usize,
}

const EMPTY_FRAME: TrapFrame = TrapFrame {
    regs: [0; 32],
    sepc: 0,
    sstatus: 0,
    scause: 0,
    stval: 0,
};

#[derive(Clone, Copy)]
struct Cap {
    ep: u8,
    rights: u8,
    valid: bool,
}

const EMPTY_CAP: Cap = Cap { ep: 0, rights: 0, valid: false };

#[derive(Clone, Copy, PartialEq, Eq)]
struct Message {
    bytes: [u8; MESSAGE_SIZE],
}

const EMPTY_MSG: Message = Message { bytes: [0; MESSAGE_SIZE] };

#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskState {
    Unused,
    Ready,
    Running,
    BlockedRecv { ep: u8, ptr: usize },
    BlockedSend { ep: u8, msg: Message },
    Dead { code: usize },
    Faulted,
}

#[derive(Clone, Copy)]
struct Task {
    state: TaskState,
    root: usize,
    frame: TrapFrame,
    caps: [Cap; CAPS_PER_TASK],
}

const EMPTY_TASK: Task = Task {
    state: TaskState::Unused,
    root: 0,
    frame: EMPTY_FRAME,
    caps: [EMPTY_CAP; CAPS_PER_TASK],
};

static mut TASKS: [Task; MAX_TASKS] = [EMPTY_TASK; MAX_TASKS];

/// A single-bit spinlock serializes all kernel critical sections.
/// It is never held while a task executes in U-mode.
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
            if self
                .locked
                .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return;
            }
            while self.locked.load(Ordering::Relaxed) {
                core::hint::spin_loop();
            }
        }
    }

    #[inline]
    fn release(&self) {
        self.locked.store(false, Ordering::Release);
    }
}

static KERNEL_LOCK: SpinLock = SpinLock::new();
static BOOT_RELEASE: AtomicBool = AtomicBool::new(false);
static ONLINE_COUNT: AtomicUsize = AtomicUsize::new(0);

/// One independent 16 KiB trap stack per hart. `HART_STACKS` must be aligned
/// to `HART_STACK_SIZE`: the trap vector recovers the hart index from `sp`.
#[derive(Clone, Copy)]
#[repr(C, align(16384))]
struct HartStack([u8; HART_STACK_SIZE]);

#[repr(C, align(16384))]
struct HartStackSet([HartStack; MAX_HARTS]);

#[no_mangle]
static mut HART_STACKS: HartStackSet =
    HartStackSet([HartStack([0; HART_STACK_SIZE]); MAX_HARTS]);

/// The task currently owned by each hart (only accessed under KERNEL_LOCK).
static mut HART_CURRENT: [usize; MAX_HARTS] = [NO_TASK; MAX_HARTS];
/// Which harts have actually entered U-mode at least once (for diagnostics).
static mut HART_USED: [bool; MAX_HARTS] = [false; MAX_HARTS];
/// Fair round-robin cursor for the next ready task (only under KERNEL_LOCK).
static mut SCAN_CURSOR: usize = 0;

fn hart_stack_top(hart: usize) -> usize {
    (addr_of_mut!(HART_STACKS) as *mut HartStackSet as usize)
        + (hart + 1) * HART_STACK_SIZE
}

#[derive(Clone, Copy)]
struct Endpoint {
    used: bool,
    buf: Option<Message>,
}

const EMPTY_ENDPOINT: Endpoint = Endpoint { used: false, buf: None };
static mut ENDPOINTS: [Endpoint; MAX_ENDPOINTS] = [EMPTY_ENDPOINT; MAX_ENDPOINTS];

#[repr(C, align(4096))]
struct Arena([u8; ARENA_PAGES * PAGE_SIZE]);
static mut ARENA: Arena = Arena([0; ARENA_PAGES * PAGE_SIZE]);
static mut NEXT_PAGE: usize = 0;

static INIT_IMAGE: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/init.bin"));
static ECHO_IMAGE: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/echo.bin"));
static PROBE_IMAGE: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/probe.bin"));

// Entry, SMP secondary entry, per-hart trap vector and trap-return path.
// The frame layout must match `TrapFrame` above (288 bytes, 16-byte aligned).
// `tp` is a kernel-owned scratch register while in S-mode: trap entry uses it
// for the hart index, and the old user `tp` is saved/restored in the frame.
global_asm!(
    r#"
.section .text.init, "ax"
.balign 4
.globl _start
_start:
    # a0 = id of the hart OpenSBI booted. Hart index == physical hart id.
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
    # SBI HSM starts a secondary hart here with a0=hartid, a1=opaque.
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
    # sscratch holds this hart's trap-stack top while in U-mode.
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
    # HART_STACKS is 16 KiB aligned, each stack is 16 KiB, so the hart index
    # is simply (sp - HART_STACKS) >> 14. Restore sscratch to this stack top.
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
    sret

.globl enter_first
enter_first:
    # a0 = pointer to the selected task frame, a1 = target hart index.
    # Copy the frame onto that hart's trap stack, then use the normal return
    # path. This lets a hart enter U-mode without pretending to have trapped.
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

// ---------------------------------------------------------------------------
// SBI console and shutdown (OpenSBI's legacy putchar and SRST extension).
// ---------------------------------------------------------------------------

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
            inlateout("a0") a0 => a0_out,
            inlateout("a1") a1 => a1_out,
            in("a2") arg2,
            options(nostack)
        );
    }
    if (a0_out as isize) == 0 {
        a1_out as isize
    } else {
        a0_out as isize
    }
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

// ---------------------------------------------------------------------------
// Physical page arena and Sv39 page tables.
// ---------------------------------------------------------------------------

fn alloc_page() -> Option<usize> {
    unsafe {
        let index = NEXT_PAGE;
        if index >= ARENA_PAGES {
            return None;
        }
        NEXT_PAGE = index + 1;
        let base = addr_of_mut!(ARENA) as *mut Arena as usize;
        let page = base + index * PAGE_SIZE;
        core::ptr::write_bytes(page as *mut u8, 0, PAGE_SIZE);
        Some(page)
    }
}

fn read_pte(table: usize, index: usize) -> u64 {
    unsafe { read_volatile((table + index * 8) as *const u64) }
}

fn write_pte(table: usize, index: usize, value: u64) {
    unsafe { write_volatile((table + index * 8) as *mut u64, value) };
}

fn create_address_space() -> Option<usize> {
    let root = alloc_page()?;
    // VPN[2] index 2 is VA 0x8000_0000 and is an S-only 1 GiB identity leaf.
    write_pte(root, 2, RAM_IDENTITY_PTE);
    Some(root)
}

fn map_user(root: usize, va: usize, pa: usize, flags: u64) -> Option<()> {
    if (va >> 38) != 0 {
        return None;
    }
    let vpn2 = (va >> 30) & 0x1ff;
    let vpn1 = (va >> 21) & 0x1ff;
    let vpn0 = (va >> 12) & 0x1ff;
    if vpn2 == 2 {
        return None; // never replace the kernel identity leaf
    }

    let mut table = root;
    for idx in [vpn2, vpn1] {
        let pte = read_pte(table, idx);
        if pte & PTE_V == 0 {
            let next = alloc_page()?;
            write_pte(table, idx, (((next >> 12) as u64) << 10) | PTE_V);
            table = next;
        } else if pte & (PTE_R | PTE_W | PTE_X) != 0 {
            return None; // an existing leaf is not a table
        } else {
            table = ((pte >> 10) << 12) as usize;
        }
    }
    if read_pte(table, vpn0) & PTE_V != 0 {
        return None;
    }
    write_pte(table, vpn0, (((pa >> 12) as u64) << 10) | flags);
    Some(())
}

fn translate_user(task: &Task, va: usize, write: bool) -> Option<usize> {
    if va >> 38 != 0 || task.root == 0 {
        return None;
    }
    let e2 = read_pte(task.root, (va >> 30) & 0x1ff);
    if e2 & PTE_V == 0 || e2 & (PTE_R | PTE_W | PTE_X) != 0 {
        return None; // kernel leaf or absent
    }
    let l1 = ((e2 >> 10) << 12) as usize;
    let e1 = read_pte(l1, (va >> 21) & 0x1ff);
    if e1 & PTE_V == 0 || e1 & (PTE_R | PTE_W | PTE_X) != 0 {
        return None;
    }
    let l0 = ((e1 >> 10) << 12) as usize;
    let leaf = read_pte(l0, (va >> 12) & 0x1ff);
    if leaf & PTE_V == 0 {
        return None;
    }
    if leaf & PTE_U == 0 {
        return None;
    }
    if write {
        if leaf & PTE_W == 0 {
            return None;
        }
    } else if leaf & PTE_R == 0 {
        return None;
    }
    Some((((leaf >> 10) << 12) as usize) | (va & (PAGE_SIZE - 1)))
}

fn user_range_ok(task: &Task, ptr: usize, len: usize, write: bool) -> bool {
    if ptr.checked_add(len).is_none() {
        return false;
    }
    for i in 0..len {
        if translate_user(task, ptr + i, write).is_none() {
            return false;
        }
    }
    true
}

fn copy_from_user(task: &Task, ptr: usize, out: &mut [u8]) -> Result<(), ()> {
    if !user_range_ok(task, ptr, out.len(), false) {
        return Err(());
    }
    for (i, slot) in out.iter_mut().enumerate() {
        let pa = translate_user(task, ptr + i, false).ok_or(())?;
        *slot = unsafe { read_volatile(pa as *const u8) };
    }
    Ok(())
}

fn copy_to_user(task: &Task, ptr: usize, data: &[u8]) -> Result<(), ()> {
    if !user_range_ok(task, ptr, data.len(), true) {
        return Err(());
    }
    for (i, &byte) in data.iter().enumerate() {
        let pa = translate_user(task, ptr + i, true).ok_or(())?;
        unsafe { write_volatile(pa as *mut u8, byte) };
    }
    // Make S-mode stores to user data visible before returning to U-mode.
    unsafe { asm!("fence rw, rw", options(nostack)) };
    Ok(())
}

fn switch_address_space(root: usize) {
    let satp = (8usize << 60) | (root >> 12);
    unsafe {
        asm!("csrw satp, {}", "sfence.vma", in(reg) satp);
    }
}

fn fence_i() {
    unsafe { asm!("fence.i", options(nostack)) };
}

// ---------------------------------------------------------------------------
// Loading embedded user images into private address spaces.
// ---------------------------------------------------------------------------

fn load_task(slot: usize, image: &[u8], arg: usize, caps: [Cap; CAPS_PER_TASK]) -> Result<(), ()> {
    if slot >= MAX_TASKS || image.is_empty() || image.len() > CODE_PAGES * PAGE_SIZE {
        return Err(());
    }
    let root = create_address_space().ok_or(())?;
    let code_pages = (image.len() + PAGE_SIZE - 1) / PAGE_SIZE;
    for page_index in 0..code_pages {
        let pa = alloc_page().ok_or(())?;
        let start = page_index * PAGE_SIZE;
        let end = core::cmp::min(start + PAGE_SIZE, image.len());
        unsafe {
            core::ptr::copy_nonoverlapping(image.as_ptr().add(start), pa as *mut u8, end - start);
        }
        map_user(root, CODE_BASE + page_index * PAGE_SIZE, pa, PTE_RXU).ok_or(())?;
    }
    for page_index in 0..STACK_PAGES {
        let pa = alloc_page().ok_or(())?;
        let va = STACK_TOP - (page_index + 1) * PAGE_SIZE;
        map_user(root, va, pa, PTE_RWU).ok_or(())?;
    }
    let mut task = EMPTY_TASK;
    task.state = TaskState::Ready;
    task.root = root;
    task.caps = caps;
    task.frame.sepc = CODE_BASE;
    task.frame.regs[2] = STACK_TOP;
    task.frame.regs[10] = arg;
    unsafe { TASKS[slot] = task };
    fence_i();
    Ok(())
}

// ---------------------------------------------------------------------------
// Capability lookup and endpoint primitives.
// ---------------------------------------------------------------------------

fn lookup_cap(task: usize, handle: usize) -> Option<Cap> {
    if handle >= CAPS_PER_TASK {
        return None;
    }
    unsafe {
        let base = addr_of!(TASKS) as *const Task;
        let cap = (*base.add(task)).caps[handle];
        if cap.valid {
            Some(cap)
        } else {
            None
        }
    }
}

fn alloc_cap(task: usize, cap: Cap) -> isize {
    unsafe {
        let base = addr_of_mut!(TASKS) as *mut Task;
        let t = &mut *base.add(task);
        for slot in 0..CAPS_PER_TASK {
            if !t.caps[slot].valid {
                t.caps[slot] = cap;
                return slot as isize;
            }
        }
    }
    ERR_NOMEM
}

fn find_blocked_receiver(ep: usize) -> Option<(usize, usize)> {
    let base = addr_of!(TASKS) as *const Task;
    for i in 0..MAX_TASKS {
        let state = unsafe { (*base.add(i)).state };
        if let TaskState::BlockedRecv { ep: e, ptr } = state {
            if e as usize == ep {
                return Some((i, ptr));
            }
        }
    }
    None
}

fn find_blocked_sender(ep: usize) -> Option<(usize, Message)> {
    let base = addr_of!(TASKS) as *const Task;
    for i in 0..MAX_TASKS {
        let state = unsafe { (*base.add(i)).state };
        if let TaskState::BlockedSend { ep: e, msg } = state {
            if e as usize == ep {
                return Some((i, msg));
            }
        }
    }
    None
}

fn promote_sender(ep: usize) {
    if let Some((sender, msg)) = find_blocked_sender(ep) {
        unsafe {
            let eps = addr_of_mut!(ENDPOINTS) as *mut Endpoint;
            (*eps.add(ep)).buf = Some(msg);
            let tasks = addr_of_mut!(TASKS) as *mut Task;
            let t = &mut *tasks.add(sender);
            t.state = TaskState::Ready;
            t.frame.regs[10] = 0; // blocked SYS_SEND completes successfully
        }
    }
}

// ---------------------------------------------------------------------------
// Syscall handlers. All return a signed value placed in the current a0.
// ---------------------------------------------------------------------------

fn sys_log(cur: usize, ptr: usize, len: usize) -> isize {
    if len > 512 {
        return ERR_INVAL;
    }
    let task = unsafe { &*(addr_of!(TASKS) as *const Task).add(cur) };
    if !user_range_ok(task, ptr, len, false) {
        return ERR_FAULT;
    }
    for i in 0..len {
        if let Some(pa) = translate_user(task, ptr + i, false) {
            putchar(unsafe { read_volatile(pa as *const u8) });
        }
    }
    0
}

fn sys_exit(cur: usize, code: usize) -> isize {
    log(b"aista: exit task=");
    log_dec(cur as u64);
    log(b" code=");
    log_dec(code as u64);
    log(b"\n");
    unsafe { (*(addr_of_mut!(TASKS) as *mut Task).add(cur)).state = TaskState::Dead { code } };
    0
}

fn sys_yield(cur: usize) -> isize {
    unsafe { (*(addr_of_mut!(TASKS) as *mut Task).add(cur)).state = TaskState::Ready };
    0
}

fn sys_endpoint(cur: usize) -> isize {
    unsafe {
        let eps = addr_of_mut!(ENDPOINTS) as *mut Endpoint;
        let mut free = None;
        for i in 0..MAX_ENDPOINTS {
            if !(*eps.add(i)).used {
                free = Some(i);
                break;
            }
        }
        let Some(ep) = free else {
            return ERR_NOMEM;
        };
        (*eps.add(ep)).used = true;
        (*eps.add(ep)).buf = None;
        alloc_cap(
            cur,
            Cap {
                ep: ep as u8,
                rights: (RIGHT_SEND | RIGHT_RECV) as u8,
                valid: true,
            },
        )
    }
}

fn sys_derive(cur: usize, old_handle: usize, requested: usize) -> isize {
    let Some(old) = lookup_cap(cur, old_handle) else {
        return ERR_BADF;
    };
    let all_rights = RIGHT_SEND | RIGHT_RECV;
    if requested == 0 || requested & !all_rights != 0 {
        return ERR_INVAL;
    }
    if requested & !(old.rights as usize) != 0 {
        return ERR_PERM;
    }
    alloc_cap(
        cur,
        Cap {
            ep: old.ep,
            rights: requested as u8,
            valid: true,
        },
    )
}

fn sys_spawn(cur: usize, image: usize, cap0: usize, cap1: usize, arg: usize) -> isize {
    if cur != 0 {
        return ERR_PERM;
    }
    let bytes: &[u8] = match image {
        IMAGE_ECHO => ECHO_IMAGE,
        IMAGE_PROBE => PROBE_IMAGE,
        _ => return ERR_INVAL,
    };
    let mut caps = [EMPTY_CAP; CAPS_PER_TASK];
    if cap0 != NO_CAP {
        match lookup_cap(cur, cap0) {
            Some(c) => caps[0] = c,
            None => return ERR_BADF,
        }
    }
    if cap1 != NO_CAP {
        match lookup_cap(cur, cap1) {
            Some(c) => caps[1] = c,
            None => return ERR_BADF,
        }
    }
    let mut free = None;
    unsafe {
        let tasks = addr_of_mut!(TASKS) as *mut Task;
        for i in 1..MAX_TASKS {
            if (*tasks.add(i)).state == TaskState::Unused {
                free = Some(i);
                break;
            }
        }
    }
    let Some(slot) = free else {
        return ERR_NOMEM;
    };
    match load_task(slot, bytes, arg, caps) {
        Ok(()) => slot as isize,
        Err(()) => ERR_NOMEM,
    }
}

fn sys_send(cur: usize, handle: usize, ptr: usize) -> isize {
    let Some(cap) = lookup_cap(cur, handle) else {
        return ERR_BADF;
    };
    if cap.rights & RIGHT_SEND as u8 == 0 {
        return ERR_PERM;
    }
    let tasks = addr_of_mut!(TASKS) as *mut Task;
    let current = unsafe { &mut *tasks.add(cur) };
    let mut msg = EMPTY_MSG;
    if copy_from_user(current, ptr, &mut msg.bytes).is_err() {
        return ERR_FAULT;
    }
    let ep = cap.ep as usize;
    if let Some((receiver_id, receiver_ptr)) = find_blocked_receiver(ep) {
        let receiver = unsafe { &mut *tasks.add(receiver_id) };
        if copy_to_user(receiver, receiver_ptr, &msg.bytes).is_err() {
            receiver.state = TaskState::Faulted;
            log(b"aista: receiver buffer disappeared\n");
            return ERR_FAULT;
        }
        receiver.state = TaskState::Ready;
        receiver.frame.regs[10] = 0; // blocked SYS_RECV completes successfully
        return 0;
    }
    let eps = addr_of_mut!(ENDPOINTS) as *mut Endpoint;
    let ep_ref = unsafe { &mut *eps.add(ep) };
    if ep_ref.buf.is_none() {
        ep_ref.buf = Some(msg);
        return 0;
    }
    current.state = TaskState::BlockedSend { ep: cap.ep, msg };
    0
}

fn sys_recv(cur: usize, handle: usize, ptr: usize, nonblocking: bool) -> isize {
    let Some(cap) = lookup_cap(cur, handle) else {
        return ERR_BADF;
    };
    if cap.rights & RIGHT_RECV as u8 == 0 {
        return ERR_PERM;
    }
    let tasks = addr_of_mut!(TASKS) as *mut Task;
    let current = unsafe { &mut *tasks.add(cur) };
    if !user_range_ok(current, ptr, MESSAGE_SIZE, true) {
        return ERR_FAULT;
    }
    let ep = cap.ep as usize;
    let eps = addr_of_mut!(ENDPOINTS) as *mut Endpoint;
    if let Some(msg) = unsafe { (*eps.add(ep)).buf } {
        if copy_to_user(current, ptr, &msg.bytes).is_err() {
            return ERR_FAULT;
        }
        unsafe { (*eps.add(ep)).buf = None };
        promote_sender(ep);
        return 0;
    }
    if let Some((sender, msg)) = find_blocked_sender(ep) {
        if copy_to_user(current, ptr, &msg.bytes).is_err() {
            return ERR_FAULT;
        }
        unsafe {
            let t = &mut *tasks.add(sender);
            t.state = TaskState::Ready;
            t.frame.regs[10] = 0;
        }
        return 0;
    }
    if nonblocking {
        return ERR_AGAIN;
    }
    current.state = TaskState::BlockedRecv {
        ep: cap.ep,
        ptr,
    };
    0
}

fn handle_ecall(cur: usize, hart: usize) {
    let regs = unsafe { (*(addr_of!(TASKS) as *const Task).add(cur)).frame.regs };
    let number = regs[17];
    let a0 = regs[10];
    let a1 = regs[11];
    let a2 = regs[12];
    let a3 = regs[13];
    let result = match number {
        SYS_LOG => sys_log(cur, a0, a1),
        SYS_EXIT => sys_exit(cur, a0),
        SYS_YIELD => sys_yield(cur),
        SYS_ENDPOINT => sys_endpoint(cur),
        SYS_DERIVE => sys_derive(cur, a0, a1),
        SYS_SPAWN => sys_spawn(cur, a0, a1, a2, a3),
        SYS_SEND => sys_send(cur, a0, a1),
        SYS_RECV => sys_recv(cur, a0, a1, false),
        SYS_NB_RECV => sys_recv(cur, a0, a1, true),
        SYS_HARTID => hart as isize,
        _ => ERR_NOSYS,
    };
    unsafe {
        (*(addr_of_mut!(TASKS) as *mut Task).add(cur)).frame.regs[10] = result as usize;
    }
}

// ---------------------------------------------------------------------------
// Trap entry, fault isolation and cooperative scheduling.
// ---------------------------------------------------------------------------

/// Quiescence/shutdown path. Must be called with KERNEL_LOCK held. It only
/// returns if the SBI shutdown call fails, so the lock is never released here.
fn finish_locked() -> ! {
    let tasks = addr_of!(TASKS) as *const Task;
    let mut exited = 0usize;
    let mut faulted = 0usize;
    let mut bad = 0usize;
    let mut blocked = 0usize;
    let used;
    unsafe {
        for i in 0..MAX_TASKS {
            match (*tasks.add(i)).state {
                TaskState::Dead { code } => {
                    exited += 1;
                    if code != 0 {
                        bad += 1;
                    }
                }
                TaskState::Faulted => faulted += 1,
                TaskState::BlockedRecv { .. } | TaskState::BlockedSend { .. } => blocked += 1,
                _ => {}
            }
        }
        used = HART_USED.iter().filter(|&&u| u).count();
    }
    if blocked > 0 {
        log(b"AISTA_DEADLOCK blocked=");
        log_dec(blocked as u64);
        log(b" harts_used=");
        log_dec(used as u64);
        log(b"\n");
        shutdown();
    }
    log(b"AISTA_DONE exited=");
    log_dec(exited as u64);
    log(b" faulted=");
    log_dec(faulted as u64);
    log(b" status=");
    log_dec(if bad == 0 { 0 } else { 1 });
    log(b" harts_used=");
    log_dec(used as u64);
    log(b"\n");
    shutdown();
}

/// Pick the next Ready task in global round-robin order. The caller must hold
/// KERNEL_LOCK; the task becomes Running and is owned by `hart`.
unsafe fn pick_ready_locked(hart: usize) -> Option<usize> {
    let tasks = addr_of_mut!(TASKS) as *mut Task;
    for offset in 0..MAX_TASKS {
        let idx = (SCAN_CURSOR + offset) % MAX_TASKS;
        if (*tasks.add(idx)).state == TaskState::Ready {
            SCAN_CURSOR = (idx + 1) % MAX_TASKS;
            (*tasks.add(idx)).state = TaskState::Running;
            HART_CURRENT[hart] = idx;
            HART_USED[hart] = true;
            return Some(idx);
        }
    }
    None
}

/// True when no task is Ready or Running. Remaining Blocked tasks then can
/// never make progress, because there is no preemptive timer that could wake
/// them. Must be called with KERNEL_LOCK held.
unsafe fn system_quiescent_locked() -> bool {
    let tasks = addr_of!(TASKS) as *const Task;
    for i in 0..MAX_TASKS {
        match (*tasks.add(i)).state {
            TaskState::Ready | TaskState::Running => return false,
            _ => {}
        }
    }
    true
}

/// Enter the scheduler for a hart that does not currently own a task (boot,
/// secondary start, or after the hart's previous task blocked/exited/yielded).
fn start_hart(hart: usize) -> ! {
    KERNEL_LOCK.acquire();
    loop {
        unsafe {
            if let Some(next) = pick_ready_locked(hart) {
                let task = &*(addr_of!(TASKS) as *const Task).add(next);
                switch_address_space(task.root);
                let frame = addr_of!(task.frame);
                KERNEL_LOCK.release();
                enter_first(frame, hart);
            }
            if system_quiescent_locked() {
                finish_locked();
            }
        }
        KERNEL_LOCK.release();
        core::hint::spin_loop();
        KERNEL_LOCK.acquire();
    }
}

/// Called by the trap vector with KERNEL_LOCK not yet held. It returns either
/// the same per-hart stack frame to resume the current task, or that frame
/// filled with the next task's saved state.
#[no_mangle]
extern "C" fn trap_handler(frame: *mut TrapFrame, hart: usize) -> *mut TrapFrame {
    unsafe {
        let tasks = addr_of_mut!(TASKS) as *mut Task;
        let incoming = *frame;
        KERNEL_LOCK.acquire();

        if incoming.sstatus & (1usize << 8) != 0 {
            // An exception taken while already in S-mode is a kernel bug.
            log(b"aista: S-mode exception hart=");
            log_dec(hart as u64);
            log(b" cause=");
            log_hex(incoming.scause as u64);
            log(b" sepc=");
            log_hex(incoming.sepc as u64);
            log(b" stval=");
            log_hex(incoming.stval as u64);
            log(b"\n");
            panic!("S-mode exception");
        }

        let cur = HART_CURRENT[hart];
        let keep_current;
        if cur != NO_TASK {
            let current = &mut *tasks.add(cur);
            current.frame = incoming;
            let cause = incoming.scause;
            if cause == 8 {
                handle_ecall(cur, hart);
                // On RISC-V, sepc still points at the ecall instruction; resume at
                // the following instruction after the syscall completes.
                (*tasks.add(cur)).frame.sepc = incoming.sepc.wrapping_add(4);
            } else {
                // Hardware-enforced fault in U-mode: isolate by killing only the task.
                (*tasks.add(cur)).state = TaskState::Faulted;
                log(b"aista: fault task=");
                log_dec(cur as u64);
                log(b" cause=");
                log_dec(cause as u64);
                log(b" stval=");
                log_hex(incoming.stval as u64);
                log(b" pc=");
                log_hex(incoming.sepc as u64);
                log(b" hart=");
                log_dec(hart as u64);
                log(b"\n");
            }
            keep_current = (*tasks.add(cur)).state == TaskState::Running;
            if !keep_current && HART_CURRENT[hart] == cur {
                HART_CURRENT[hart] = NO_TASK;
            }
        } else {
            // A trap with no owned task means the trap path itself is broken.
            log(b"aista: trap without current task hart=");
            log_dec(hart as u64);
            log(b" cause=");
            log_hex(incoming.scause as u64);
            log(b" sepc=");
            log_hex(incoming.sepc as u64);
            log(b"\n");
            panic!("trap without current task");
        }

        if keep_current {
            *frame = (*tasks.add(cur)).frame;
            KERNEL_LOCK.release();
            return frame;
        }

        // The old task blocked, yielded, exited, or faulted. Acquire a new one.
        loop {
            if let Some(next) = pick_ready_locked(hart) {
                let task = &mut *tasks.add(next);
                switch_address_space(task.root);
                *frame = task.frame;
                KERNEL_LOCK.release();
                return frame;
            }
            if system_quiescent_locked() {
                finish_locked();
            }
            // Other harts still own Running tasks; wait for them to wake or
            // terminate. There is no preemption, so spinning is sufficient.
            KERNEL_LOCK.release();
            core::hint::spin_loop();
            KERNEL_LOCK.acquire();
        }
    }
}

#[no_mangle]
extern "C" fn secondary_main(hartid: usize) -> ! {
    if hartid >= MAX_HARTS {
        loop {
            core::hint::spin_loop();
        }
    }
    let stack = hart_stack_top(hartid);
    unsafe {
        asm!(
            "csrw sie, zero",
            "csrw stvec, {}",
            "csrw sscratch, {}",
            "mv tp, {}",
            in(reg) trap_vector as usize,
            in(reg) stack,
            in(reg) hartid,
        );
    }
    ONLINE_COUNT.fetch_add(1, Ordering::AcqRel);
    while !BOOT_RELEASE.load(Ordering::Acquire) {
        core::hint::spin_loop();
    }
    start_hart(hartid);
}

#[no_mangle]
pub extern "C" fn kmain(hartid: usize) -> ! {
    if hartid >= MAX_HARTS {
        loop {
            core::hint::spin_loop();
        }
    }
    let stack = hart_stack_top(hartid);
    unsafe {
        asm!(
            "csrw sie, zero",
            "csrw stvec, {}",
            "csrw sscratch, {}",
            in(reg) trap_vector as usize,
            in(reg) stack,
        );
    }
    log(b"aistaCore: QEMU RV64 microkernel (SMP)\n");
    if load_task(0, INIT_IMAGE, 0, [EMPTY_CAP; CAPS_PER_TASK]).is_err() {
        panic!("cannot load init image");
    }
    // The boot hart is already online. Start every other possible physical
    // hart through SBI HSM; absent harts return an error and are skipped.
    ONLINE_COUNT.store(1, Ordering::Release);
    let mut expected = 1usize;
    for h in 0..MAX_HARTS {
        if h == hartid {
            continue;
        }
        let rc = sbi_call(
            0x4853_4D, // "HSM"
            0,         // sbi_hart_start
            h,
            secondary_entry as usize,
            0,
        );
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
    BOOT_RELEASE.store(true, Ordering::Release);
    start_hart(hartid);
}
