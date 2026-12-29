//! Multi-hart concurrent legal-mutation SMP fuzzer (`AISTA_RANDOM_SUITE`).
//!
//! Each worker owns:
//!   - slot 0: Untyped memory capability (8 pages)
//!   - slot 1: own AddressSpace capability (MAP | UNMAP | PROTECT)
//!   - slot 2: shared team Endpoint (SEND | RECV)
//!   - slot 3: shared team Notification (NOTIFY | WAIT)
//!
//! Four workers run concurrently on 4 harts, executing 256 deterministic
//! pseudo-random rounds of legal & negative kernel mutations (Untyped retype,
//! Frame map/write/protect/unmap, Endpoint derive/revoke/send/recv,
//! Notification signal/poll, tagged handle stale-tag rejection, AccountingInfo)
//! and cleaning up every allocated object so init verifies zero resource leaks.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, syscall};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    exit(99)
}

fn next(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(seed: usize) -> ! {
    let mut rng = (seed as u64) ^ 0x517c_c1b7_2722_0a95;
    let ut = syscall(SYS_CAP_RESOLVE, 0, 0, 0, 0);
    let own_as = syscall(SYS_CAP_RESOLVE, 1, 0, 0, 0);
    let team_ep = syscall(SYS_CAP_RESOLVE, 2, 0, 0, 0);
    let team_notif = syscall(SYS_CAP_RESOLVE, 3, 0, 0, 0);
    if ut < 0 || own_as < 0 || team_ep < 0 || team_notif < 0 {
        exit(10);
    }
    let ut = ut as usize;
    let own_as = own_as as usize;
    let team_ep = team_ep as usize;
    let team_notif = team_notif as usize;

    // Retype 2 persistent working frames from our Untyped pool plus 1 local
    // endpoint and 1 local notification, then exercise concurrent mutations.
    let f0 = syscall(SYS_UNTYPED_RETYPE, ut, OBJ_FRAME, 0, 0);
    let f1 = syscall(SYS_UNTYPED_RETYPE, ut, OBJ_FRAME, 0, 0);
    if f0 < 0 || f1 < 0 {
        exit(11);
    }
    let frames = [f0 as usize, f1 as usize];
    let mut mapped = [false, false];
    let vas = [0x6800_0000usize, 0x6800_1000usize];
    let mut stale_handle = 0usize;

    for round in 0..256usize {
        let x = next(&mut rng);
        match x & 7 {
            0 => {
                // Map, write, readback, downgrade RW->R, or unmap a frame.
                let i = ((x >> 8) as usize) & 1;
                if !mapped[i] {
                    if syscall(SYS_MAP, own_as, frames[i], vas[i], PROT_READ | PROT_WRITE) != 0 {
                        exit(20);
                    }
                    mapped[i] = true;
                    let val = (round as u64) ^ 0xdead_beef_0000_0000 ^ (seed as u64);
                    unsafe { core::ptr::write_volatile(vas[i] as *mut u64, val) };
                    let got = unsafe { core::ptr::read_volatile(vas[i] as *const u64) };
                    if got != val {
                        exit(21);
                    }
                } else if (x >> 16) & 1 == 0 {
                    // Downgrade to R and verify read still works; reject upgrade to W.
                    if syscall(SYS_PROTECT, own_as, vas[i], PROT_READ, 0) != 0 {
                        exit(22);
                    }
                    let _ = unsafe { core::ptr::read_volatile(vas[i] as *const u64) };
                    if syscall(SYS_PROTECT, own_as, vas[i], PROT_READ | PROT_WRITE, 0) != ERR_PERM
                    {
                        exit(23);
                    }
                } else {
                    if syscall(SYS_UNMAP, own_as, vas[i], 0, 0) != 0 {
                        exit(24);
                    }
                    mapped[i] = false;
                }
            }
            1 => {
                // Derive + revoke + stale-tag rejection on team notification.
                let d1 = syscall(SYS_DERIVE, team_notif, RIGHT_NOTIFY, 0, 0);
                if d1 < 0 {
                    exit(30);
                }
                let d2 = syscall(SYS_DERIVE, d1 as usize, RIGHT_NOTIFY, 0, 0);
                if d2 < 0 {
                    exit(31);
                }
                if syscall(SYS_REVOKE, d1 as usize, 0, 0, 0) != 0 {
                    exit(32);
                }
                if syscall(SYS_NOTIFY_SIGNAL, d2 as usize, 1, 0, 0) != ERR_BADF {
                    exit(33);
                }
                if syscall(SYS_CAP_DELETE, d1 as usize, 0, 0, 0) != 0 {
                    exit(34);
                }
                stale_handle = d1 as usize;
            }
            2 => {
                // Concurrent signal & poll on shared team notification across harts.
                let bit = 1usize << ((x >> 12) & 15);
                if syscall(SYS_NOTIFY_SIGNAL, team_notif, bit, 0, 0) != 0 {
                    exit(40);
                }
                let mut w = 0u64;
                let rc = syscall(
                    SYS_NOTIFY_POLL,
                    team_notif,
                    &mut w as *mut u64 as usize,
                    0xffff,
                    0,
                );
                if rc != 0 && rc != ERR_AGAIN {
                    exit(41);
                }
            }
            3 => {
                // Concurrent non-blocking send/recv probe on shared team endpoint.
                let msg = [0x4655_5a5a_0000_0000u64 | (round as u64), seed as u64, x, 0];
                let mut out = [0u64; 4];
                if (x >> 10) & 1 == 0 {
                    // Use nonblocking NB_RECV so concurrent workers never deadlock.
                    let rc = syscall(SYS_NB_RECV, team_ep, out.as_mut_ptr() as usize, 0, 0);
                    if rc != 0 && rc != ERR_AGAIN {
                        exit(50);
                    }
                } else {
                    // Tagged send with 0 caps is nonblocking (returns 0 or ERR_AGAIN).
                    let rc = syscall(
                        SYS_CAP_SEND_TAGGED,
                        team_ep,
                        msg.as_ptr() as usize,
                        0,
                        0,
                    );
                    if rc != 0 && rc != ERR_AGAIN {
                        exit(51);
                    }
                }
            }
            4 => {
                // Reject stale generation-tagged handle and W^X attempts.
                if stale_handle != 0 {
                    if syscall(SYS_CAP_DELETE, stale_handle, 0, 0, 0) != ERR_BADF {
                        exit(60);
                    }
                }
                if syscall(
                    SYS_MAP,
                    own_as,
                    frames[0],
                    0x6900_0000,
                    PROT_READ | PROT_WRITE | PROT_EXEC,
                ) != ERR_INVAL
                {
                    exit(61);
                }
            }
            5 => {
                // Verify structured accounting snapshot stays coherent under SMP load.
                let mut info = AccountingInfo {
                    abi_version: 0,
                    tasks_used: 0,
                    tasks_max: 0,
                    endpoints_used: 0,
                    notifications_used: 0,
                    as_used: 0,
                    replies_used: 0,
                    mmios_used: 0,
                    untyped_used: 0,
                    arena_pages_used: 0,
                    arena_pages_total: 0,
                    user_frames_used: 0,
                    pt_pages_used: 0,
                    banked_frames: 0,
                    untyped_pages_reserved: 0,
                    kernel_static_bytes: 0,
                };
                if syscall(
                    SYS_ACCOUNTING_INFO,
                    &mut info as *mut AccountingInfo as usize,
                    ACCOUNTING_INFO_SIZE,
                    0,
                    0,
                ) != 0
                {
                    exit(70);
                }
                if info.abi_version != ABI_VERSION as u64
                    || info.arena_pages_used > info.arena_pages_total
                    || info.tasks_used == 0
                {
                    exit(71);
                }
            }
            6 => {
                // Short-lived Untyped-retyped object create + immediate delete.
                let rc = if (x >> 9) & 1 == 0 {
                    syscall(SYS_UNTYPED_RETYPE, ut, OBJ_ENDPOINT, 0, 0)
                } else {
                    syscall(SYS_UNTYPED_RETYPE, ut, OBJ_NOTIFICATION, 0, 0)
                };
                if rc >= 0 {
                    if syscall(SYS_CAP_DELETE, rc as usize, 0, 0, 0) != 0 {
                        exit(80);
                    }
                } else if rc != ERR_NOMEM {
                    exit(81);
                }
            }
            _ => {
                if syscall(SYS_YIELD, 0, 0, 0, 0) != 0 {
                    exit(85);
                }
            }
        }
    }

    for i in 0..2 {
        if mapped[i] {
            if syscall(SYS_UNMAP, own_as, vas[i], 0, 0) != 0 {
                exit(88);
            }
        }
        if syscall(SYS_CAP_DELETE, frames[i], 0, 0, 0) != 0 {
            exit(89);
        }
    }
    exit(0)
}
