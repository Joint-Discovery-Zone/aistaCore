//! Common user-mode startup and syscall gateway.
//! Included as a module by each user image. The kernel sets sp and a0 before
//! `sret`; this image never links libstd, libc, or kernel symbols.
#![allow(dead_code)]
use core::arch::{asm, global_asm};
use aista_abi::*;

global_asm!(
    r#"
.section .text.init, "ax"
.balign 4
.globl _start
_start:
    call service_main
1:
    j 1b
"#
);

/// Enter S-mode through `ecall`. a0 carries arguments and the signed return value.
#[inline(never)]
pub fn syscall(n: usize, a0: usize, a1: usize, a2: usize, a3: usize) -> isize {
    syscall5(n, a0, a1, a2, a3, 0)
}

/// Five-argument form used by `SYS_TASK_CREATE`.
#[inline(never)]
pub fn syscall5(
    n: usize,
    a0: usize,
    a1: usize,
    a2: usize,
    a3: usize,
    a4: usize,
) -> isize {
    let ret: isize;
    unsafe {
        asm!(
            "ecall",
            inlateout("a0") a0 => ret,
            in("a1") a1,
            in("a2") a2,
            in("a3") a3,
            in("a4") a4,
            in("a7") n,
            options(nostack)
        );
    }
    ret
}

/// Copy a borrowed byte string into the kernel log. No trailing NUL is needed.
pub fn log(text: &str) {
    let _ = syscall(SYS_LOG, text.as_ptr() as usize, text.len(), 0, 0);
}

const LOG_LINE_MAX: usize = 192;

/// Builds one log line in user memory so it reaches the kernel as a single
/// syscall; interleaved output from other harts can only land between lines.
pub struct LogLine {
    buf: [u8; LOG_LINE_MAX],
    len: usize,
}

impl LogLine {
    pub fn new() -> Self {
        Self { buf: [0; LOG_LINE_MAX], len: 0 }
    }

    pub fn push(&mut self, text: &str) -> &mut Self {
        for &b in text.as_bytes() {
            if self.len < self.buf.len() {
                self.buf[self.len] = b;
                self.len += 1;
            }
        }
        self
    }

    pub fn push_dec(&mut self, mut value: usize) -> &mut Self {
        let mut digits = [0u8; 20];
        let mut i = digits.len();
        loop {
            i -= 1;
            digits[i] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        while i < digits.len() {
            if self.len < self.buf.len() {
                self.buf[self.len] = digits[i];
                self.len += 1;
            }
            i += 1;
        }
        self
    }

    pub fn emit(&self) {
        let _ = syscall(SYS_LOG, self.buf.as_ptr() as usize, self.len, 0, 0);
    }
}

pub fn log_line(prefix: &str, value: usize, suffix: &str) {
    let mut line = LogLine::new();
    line.push(prefix).push_dec(value).push(suffix);
    line.emit();
}

pub fn log_parts(a: &str, b: &str, c: &str) {
    let mut line = LogLine::new();
    line.push(a).push(b).push(c);
    line.emit();
}

/// Append an unsigned decimal number to the kernel log.
#[allow(dead_code)]
pub fn log_dec(mut value: usize) {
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
    let digits = &buf[i..];
    let _ = syscall(SYS_LOG, digits.as_ptr() as usize, digits.len(), 0, 0);
}

/// Terminate this task. The kernel does not return to user mode afterward.
pub fn exit(code: usize) -> ! {
    let _ = syscall(SYS_EXIT, code, 0, 0, 0);
    loop {
        unsafe { asm!("ebreak") };
    }
}
