//! Call/reply server used by init's one-shot Reply tests.
//! Handle 0 is a receive-only endpoint capability. arg:
//!   0: same as 3;
//!   3: serve three sequential calls, rejecting forged/replayed reply each time;
//!   1: receive a call and exit without replying (Reply capability death);
//!   2: wait for notification handle 1, receive a call from a dead caller,
//!      require REPLY to consume its capability and return ERR_NOENT.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("replier: panic\n");
    exit(99)
}

const REPLY_MAGIC: u64 = 0x5245_504c_594f_4b31;

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    let mut request = [0u64; 4];
    if arg == 4 {
        // Opt-in fault suite: arm one copy fault. The first receive must fail
        // before installing Reply or dequeuing the call; retrying the same
        // slot/buffer must observe the original request and permit one reply.
        if syscall(SYS_TEST_FAULT, 0, 0, 0, 0) != 0 { exit(13); }
        if syscall(SYS_RECV_REPLY, 0, request.as_mut_ptr() as usize, 12, 0) != ERR_FAULT {
            exit(14);
        }
    }
    let rc = syscall(
        SYS_RECV_REPLY,
        0,
        request.as_mut_ptr() as usize,
        12,
        0,
    );
    if rc <= 0 {
        log("replier: receive failed rc=");
        log_dec(rc as usize);
        log("\n");
        exit(2);
    }
    if arg == 1 {
        // Deliberately drop the Reply capability by terminating. The kernel
        // must wake the caller with an error rather than leave it blocked.
        exit(0);
    }
    let reply = rc as usize;
    if arg == 2 {
        // Receiving the call is proof that the caller's request was queued
        // (and caller is blocked). Tell init using bit 1, then wait until it
        // has killed the caller (bit 2) before attempting the reply.
        if syscall(SYS_NOTIFY_SIGNAL, 1, 1, 0, 0) != 0 { exit(7); }
        let mut word = 0u64;
        if syscall(SYS_NOTIFY_WAIT, 1, &mut word as *mut u64 as usize, 2, 0) != 0 || word != 2 {
            exit(11);
        }
        let mut answer = [0u64; 4];
        // The caller was killed after queueing this call. The Reply
        // capability is still delivered so the server can observe failure,
        // but it can never modify the dead caller's address space.
        if syscall(SYS_REPLY, reply, answer.as_mut_ptr() as usize, 0, 0) != ERR_NOENT {
            exit(8);
        }
        exit(0);
    }
    let mut answer = [0u64; 4];
    answer[0] = request[0].wrapping_add(1);
    answer[1] = REPLY_MAGIC;
    answer[2] = request[2] ^ 0x55aa_55aa_1234_5678;

    // A forged handle must fail before any reply state is touched.
    if syscall(SYS_REPLY, 63, answer.as_ptr() as usize, 0, 0) != ERR_BADF {
        exit(4);
    }
    if arg == 5 {
        // Opt-in fault suite site 3: inject copy-from-user fault on SYS_REPLY.
        // The Reply capability must remain valid so the subsequent retry succeeds.
        if syscall(SYS_TEST_FAULT, 3, 0, 0, 0) != 0 {
            exit(15);
        }
        if syscall(SYS_REPLY, reply, answer.as_ptr() as usize, 0, 0) != ERR_FAULT {
            exit(16);
        }
    }
    if syscall(SYS_REPLY, reply, answer.as_ptr() as usize, 0, 0) != 0 {
        exit(5);
    }
    // The same slot is now empty. Replay must fail even if the server itself
    // obtains another handle later; here ERR_BADF is the expected stale cap.
    if syscall(SYS_REPLY, reply, answer.as_ptr() as usize, 0, 0) != ERR_BADF {
        exit(6);
    }
    if arg == 3 {
        for _ in 1..3 {
            let next = syscall(
                SYS_RECV_REPLY,
                0,
                request.as_mut_ptr() as usize,
                12,
                0,
            );
            if next <= 0 {
                exit(9);
            }
            let handle = next as usize;
            answer[0] = request[0].wrapping_add(1);
            answer[1] = REPLY_MAGIC;
            answer[2] = request[2] ^ 0x55aa_55aa_1234_5678;
            if syscall(SYS_REPLY, handle, answer.as_ptr() as usize, 0, 0) != 0 {
                exit(10);
            }
            if syscall(SYS_REPLY, handle, answer.as_ptr() as usize, 0, 0) != ERR_BADF {
                exit(11);
            }
        }
    }
    exit(0)
}
