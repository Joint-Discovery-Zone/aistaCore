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
//! This is a bounded educational/prototype kernel, not POSIX/Linux compatible.
#![no_std]
#![no_main]
#![allow(static_mut_refs)]

use core::arch::{asm, global_asm};
use core::panic::PanicInfo;
use core::ptr::{addr_of, addr_of_mut, read_volatile, write_volatile};
use aista_abi::*;

const PAGE_SIZE: usize = 4096;
const MAX_TASKS: usize = 4;
const MAX_ENDPOINTS: usize = 8;
const CAPS_PER_TASK: usize = 8;
const ARENA_PAGES: usize = 128;
const CODE_PAGES: usize = 4;
const STACK_PAGES: usize = 4;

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
static mut CURRENT: usize = 0;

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

// Entry, trap vector, trap-return path and the shared kernel trap stack.
// The frame layout must match `TrapFrame` above (288 bytes, 16-byte aligned).
global_asm!(
    r#"
.section .text.init, "ax"
.balign 4
.globl _start
_start:
    la sp, kstack_top
    la t0, __bss_start
    la t1, __bss_end
1:
    bgeu t0, t1, 2f
    sd zero, 0(t0)
    addi t0, t0, 8
    j 1b
2:
    call kmain
3:
    j 3b

.section .text.trap, "ax"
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
    la t0, kstack_top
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
    la sp, kstack_top
    csrrw sp, sscratch, sp
    sret

.section .bss.stack, "aw", @nobits
.balign 16
kstack_bottom:
    .space 16384
kstack_top:
"#
);

extern "C" {
    fn trap_vector();
    fn trap_restore(frame: *const TrapFrame) -> !;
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

fn handle_ecall(cur: usize) {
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
        _ => ERR_NOSYS,
    };
    unsafe {
        (*(addr_of_mut!(TASKS) as *mut Task).add(cur)).frame.regs[10] = result as usize;
    }
}

// ---------------------------------------------------------------------------
// Trap entry, fault isolation and cooperative scheduling.
// ---------------------------------------------------------------------------

fn finish() -> ! {
    let tasks = addr_of!(TASKS) as *const Task;
    let mut exited = 0usize;
    let mut faulted = 0usize;
    let mut bad = 0usize;
    let mut blocked = 0usize;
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
    }
    if blocked > 0 {
        log(b"AISTA_DEADLOCK blocked=");
        log_dec(blocked as u64);
        log(b"\n");
        shutdown();
    }
    log(b"AISTA_DONE exited=");
    log_dec(exited as u64);
    log(b" faulted=");
    log_dec(faulted as u64);
    log(b" status=");
    log_dec(if bad == 0 { 0 } else { 1 });
    log(b"\n");
    shutdown();
}

fn dispatch(cur: usize, frame: *mut TrapFrame) -> *mut TrapFrame {
    unsafe {
        let tasks = addr_of_mut!(TASKS) as *mut Task;
        if (*tasks.add(cur)).state == TaskState::Running {
            *frame = (*tasks.add(cur)).frame;
            return frame;
        }
        for offset in 1..=MAX_TASKS {
            let next = (cur + offset) % MAX_TASKS;
            if (*tasks.add(next)).state == TaskState::Ready {
                (*tasks.add(next)).state = TaskState::Running;
                CURRENT = next;
                switch_address_space((*tasks.add(next)).root);
                *frame = (*tasks.add(next)).frame;
                return frame;
            }
        }
    }
    finish();
}

#[no_mangle]
extern "C" fn trap_handler(frame: *mut TrapFrame) -> *mut TrapFrame {
    unsafe {
        let cur = CURRENT;
        let tasks = addr_of_mut!(TASKS) as *mut Task;
        let incoming = *frame;
        (*tasks.add(cur)).frame = incoming;
        let cause = incoming.scause;

        if incoming.sstatus & (1usize << 8) != 0 {
            // An exception taken while already in S-mode is a kernel bug.
            log(b"aista: S-mode exception cause=");
            log_hex(cause as u64);
            log(b" sepc=");
            log_hex(incoming.sepc as u64);
            log(b" stval=");
            log_hex(incoming.stval as u64);
            log(b"\n");
            panic!("S-mode exception");
        }

        if cause == 8 {
            handle_ecall(cur);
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
            log(b"\n");
        }
        dispatch(cur, frame)
    }
}

#[no_mangle]
pub extern "C" fn kmain() -> ! {
    unsafe {
        asm!(
            "csrw sie, zero",
            "csrw sscratch, zero",
            "csrw stvec, {}",
            in(reg) trap_vector as usize,
        );
    }
    log(b"aistaCore: QEMU RV64 microkernel\n");
    if load_task(0, INIT_IMAGE, 0, [EMPTY_CAP; CAPS_PER_TASK]).is_err() {
        panic!("cannot load init image");
    }
    unsafe {
        TASKS[0].state = TaskState::Running;
        CURRENT = 0;
    }
    switch_address_space(unsafe { TASKS[0].root });
    unsafe { trap_restore(addr_of!(TASKS[0].frame)) }
}
