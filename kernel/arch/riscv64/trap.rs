//! RISC-V 64 boot entry, secondary hart entry, trap vector, context restore,
//! per-hart trap stacks, and low-level CSR helpers.
#![allow(static_mut_refs)]

use core::arch::{asm, global_asm};
use core::ptr::addr_of_mut;

pub const MAX_HARTS: usize = 4;
/// Per-hart kernel trap stack. Must stay in sync with the assembly below.
pub const HART_STACK_SIZE: usize = 16384;
const _: () = assert!(HART_STACK_SIZE == 16384);
const _: () = assert!(MAX_HARTS == 4);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrapFrame {
    /// x0..x31; x0 is a placeholder. x2 is user sp, x10..x17 are a0..a7.
    pub regs: [usize; 32],
    pub sepc: usize,
    pub sstatus: usize,
    pub scause: usize,
    pub stval: usize,
}

pub const EMPTY_FRAME: TrapFrame = TrapFrame {
    regs: [0; 32],
    sepc: 0,
    sstatus: 0,
    scause: 0,
    stval: 0,
};

#[derive(Clone, Copy)]
#[repr(C, align(16384))]
struct HartStack([u8; HART_STACK_SIZE]);

#[repr(C, align(16384))]
struct HartStackSet([HartStack; MAX_HARTS]);

#[no_mangle]
static mut HART_STACKS: HartStackSet = HartStackSet([HartStack([0; HART_STACK_SIZE]); MAX_HARTS]);

pub fn hart_stack_top(hart: usize) -> usize {
    addr_of_mut!(HART_STACKS) as *mut HartStackSet as usize + (hart + 1) * HART_STACK_SIZE
}

pub fn hart_stacks_total_bytes() -> usize {
    MAX_HARTS * HART_STACK_SIZE
}

#[inline]
pub fn current_hart() -> usize {
    let hart: usize;
    unsafe { asm!("mv {}, tp", out(reg) hart, options(nostack, nomem)) };
    hart
}

pub fn init_hart_trap(hart: usize) {
    unsafe {
        asm!("csrw stvec, {}", in(reg) trap_vector as *const () as usize);
        asm!("csrw sscratch, {}", in(reg) hart_stack_top(hart));
        // Enable SSIE (bit 1), STIE (bit 5), SEIE (bit 9); global SIE stays
        // clear in S-mode so traps never nest, while WFI still wakes on all 3.
        asm!("csrw sie, {}", in(reg) 0x222usize);
    }
}

/// Wait for an enabled interrupt (SSIP, STIP, SEIP) even with sstatus.SIE=0.
/// Per RISC-V Privileged Spec, WFI retires immediately when `(sip & sie) != 0`.
#[inline]
pub fn wfi() {
    unsafe { asm!("wfi", options(nostack, nomem)) };
}

#[inline]
pub fn read_sip() -> usize {
    let v: usize;
    unsafe { asm!("csrr {}, sip", out(reg) v, options(nostack, nomem)) };
    v
}

#[inline]
pub fn clear_ssip() {
    unsafe { asm!("csrc sip, {}", in(reg) 2usize, options(nostack, nomem)) };
}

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
    mv tp, a0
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
    // Return to U-mode: preserve UXL=2, clear SIE/SPP/SUM, set SPIE=1.
    csrr t0, sstatus
    li t1, 0x40122
    not t1, t1
    and t0, t0, t1
    ori t0, t0, 0x20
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
    pub fn trap_vector();
    pub fn secondary_entry();
    pub fn enter_first(frame: *const TrapFrame, hart: usize) -> !;
}
