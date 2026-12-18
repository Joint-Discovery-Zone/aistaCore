//! Boot init / acceptance test running in U-mode.
//!
//! It spawns two fault probes and an echo server, injects three messages
//! through a send-only/receive-only capability split, verifies the replies and
//! asks echo to terminate. It cannot touch another task's memory.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("init: panic");
    exit(99)
}

fn fail(what: &str) -> ! {
    log("init: FAILED ");
    log(what);
    log("\n");
    exit(1)
}

fn expect_zero(rc: isize, what: &str) {
    if rc != 0 {
        fail(what);
    }
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    log("init: user mode online\n");
    let hart = syscall(SYS_HARTID, 0, 0, 0, 0);
    log("init: running on hart ");
    log_dec(hart as usize);
    log("\n");

    // Every task starts with an empty capability table.
    let req = syscall(SYS_ENDPOINT, 0, 0, 0, 0);
    let rep = syscall(SYS_ENDPOINT, 0, 0, 0, 0);
    if req < 0 || rep < 0 {
        fail("endpoint creation");
    }
    let echo_recv = syscall(SYS_DERIVE, req as usize, RIGHT_RECV, 0, 0);
    let echo_send = syscall(SYS_DERIVE, rep as usize, RIGHT_SEND, 0, 0);
    if echo_recv < 0 || echo_send < 0 {
        fail("rights reduction");
    }

    // A receive-only handle on req must not be accepted for sending, even
    // though init also owns the original full-rights handle to that endpoint.
    let probe_msg = [0u64; 4];
    let rc = syscall(SYS_SEND, echo_recv as usize, probe_msg.as_ptr() as usize, 0, 0);
    if rc != ERR_PERM {
        fail("send-right enforcement");
    }
    // A send-only handle on rep must not be accepted for receiving.
    let rc = syscall(SYS_RECV, echo_send as usize, probe_msg.as_ptr() as usize, 0, 0);
    if rc != ERR_PERM {
        fail("recv-right enforcement");
    }
    log("init: capability rights enforced\n");

    // A pointer to an unmapped user address and a pointer to RX user code
    // must both be rejected by explicit page-table checks in S-mode.
    let rc = syscall(SYS_SEND, req as usize, 0x1000, 0, 0);
    if rc != ERR_FAULT {
        fail("unmapped send buffer");
    }
    let rc = syscall(SYS_RECV, rep as usize, CODE_BASE, 0, 0);
    if rc != ERR_FAULT {
        fail("read-only receive buffer");
    }
    log("init: invalid pointers rejected\n");

    // Two deliberately misbehaving tasks: one reads a kernel page (load page
    // fault) and one stores into its own RX code page (store page fault).
    // The kernel must kill only these tasks and keep init/echo running.
    let probe0 = syscall(SYS_SPAWN, IMAGE_PROBE, NO_CAP, NO_CAP, 0);
    let probe1 = syscall(SYS_SPAWN, IMAGE_PROBE, NO_CAP, NO_CAP, 1);
    if probe0 < 0 || probe1 < 0 {
        fail("probe spawn");
    }
    let echo = syscall(SYS_SPAWN, IMAGE_ECHO, echo_recv as usize, echo_send as usize, 0);
    if echo < 0 {
        fail("echo spawn");
    }

    let mut sent = [[0u64; 4]; 3];
    for i in 0..3 {
        sent[i][0] = i as u64 + 1;
        sent[i][1] = 0x1000 + (i as u64) * 7;
        sent[i][2] = 0xDEAD_BEEF_0000_0000 | (i as u64);
        sent[i][3] = 0x5555_5555_0000_0000 | ((i as u64) << 8) | 0x3c;
    }

    // Send three requests. The second send blocks while the one-slot request
    // mailbox is full, exercising sender blocking, receiver wakeup and FIFO
    // promotion of the blocked sender's message.
    for i in 0..3 {
        let rc = syscall(SYS_SEND, req as usize, sent[i].as_ptr() as usize, 0, 0);
        expect_zero(rc, "send request");
    }

    for i in 0..3 {
        let mut got = [0u64; 4];
        let rc = syscall(SYS_RECV, rep as usize, got.as_mut_ptr() as usize, 0, 0);
        expect_zero(rc, "receive reply");
        let m = sent[i];
        let expected = [
            m[0],
            m[1] ^ 0xFFFF_FFFF,
            m[2].wrapping_add(m[0]),
            m[3] ^ 0xa5a5_5a5a_a5a5_5a5a,
        ];
        if got != expected {
            log("init: FAILED reply mismatch\n");
            exit(2);
        }
        if i == 0 {
            log("init: echo reply 0 verified\n");
        } else if i == 1 {
            log("init: echo reply 1 verified\n");
        } else {
            log("init: echo reply 2 verified\n");
        }
    }
    log("init: echo replies verified\n");

    let bye = [SHUTDOWN_MAGIC, 0, 0, 0];
    let rc = syscall(SYS_SEND, req as usize, bye.as_ptr() as usize, 0, 0);
    expect_zero(rc, "shutdown send");

    log("init: all checks passed\n");
    exit(0)
}
