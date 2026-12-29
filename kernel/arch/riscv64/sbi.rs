//! OpenSBI firmware interface and lock-isolated serial console output.
//!
//! `CONSOLE_LOCK` is strictly a leaf lock: console output never acquires any
//! kernel object, memory, or scheduler lock, and callers may emit log lines
//! atomically without holding global kernel state locks.

use crate::arch::mmu::read_time;
use core::arch::asm;
use core::sync::atomic::{AtomicBool, Ordering};

/// Preemption interval in RISC-V timebase ticks. QEMU virt runs at 10 MHz, so
/// 100_000 ticks is 10 ms. A timer interrupt makes a running U-mode task Ready.
pub const TIMER_INTERVAL: u64 = 100_000;

static CONSOLE_LOCK: AtomicBool = AtomicBool::new(false);

pub struct ConsoleGuard;

impl ConsoleGuard {
    #[inline]
    pub fn acquire() -> Self {
        loop {
            if CONSOLE_LOCK
                .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return Self;
            }
            while CONSOLE_LOCK.load(Ordering::Relaxed) {
                core::hint::spin_loop();
            }
        }
    }

    #[inline]
    pub fn write_bytes(&self, bytes: &[u8]) {
        for &b in bytes {
            putchar_raw(b);
        }
    }

    #[inline]
    pub fn write_dec(&self, mut value: u64) {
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
        self.write_bytes(&buf[i..]);
    }

    #[inline]
    pub fn write_hex(&self, value: u64) {
        self.write_bytes(b"0x");
        let mut started = false;
        let mut shift = 60i32;
        loop {
            let nibble = ((value >> shift) & 0xf) as u8;
            if nibble != 0 || started || shift == 0 {
                started = true;
                putchar_raw(if nibble < 10 {
                    b'0' + nibble
                } else {
                    b'a' + nibble - 10
                });
            }
            if shift == 0 {
                break;
            }
            shift -= 4;
        }
    }
}

impl Drop for ConsoleGuard {
    #[inline]
    fn drop(&mut self) {
        CONSOLE_LOCK.store(false, Ordering::Release);
    }
}

#[inline(never)]
pub fn sbi_call(eid: usize, fid: usize, arg0: usize, arg1: usize, arg2: usize) -> isize {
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
    if (a0_out as isize) == 0 {
        a1_out as isize
    } else {
        a0_out as isize
    }
}

#[inline]
fn putchar_raw(c: u8) {
    let _ = sbi_call(1, 0, c as usize, 0, 0);
}

pub fn log(bytes: &[u8]) {
    let guard = ConsoleGuard::acquire();
    guard.write_bytes(bytes);
}

#[allow(dead_code)]
pub fn log_dec(value: u64) {
    let guard = ConsoleGuard::acquire();
    guard.write_dec(value);
}

#[allow(dead_code)]
pub fn log_hex(value: u64) {
    let guard = ConsoleGuard::acquire();
    guard.write_hex(value);
}

pub fn shutdown() -> ! {
    let _ = sbi_call(0x5352_5354, 0, 0, 0, 0);
    let _ = sbi_call(8, 0, 0, 0, 0);
    loop {
        unsafe { asm!("wfi") };
    }
}

pub fn arm_timer() {
    let deadline = read_time().wrapping_add(TIMER_INTERVAL);
    let _ = sbi_call(0x5449_4D45, 0, deadline as usize, 0, 0);
}

pub fn send_ipi(hart: usize) {
    if hart < crate::arch::trap::MAX_HARTS {
        let _ = sbi_call(0x7350_4949, 0, 1usize << hart, 0, 0);
    }
}

pub fn hart_start(hart: usize, entry: usize, opaque: usize) -> isize {
    sbi_call(0x4853_4D, 0, hart, entry, opaque)
}
