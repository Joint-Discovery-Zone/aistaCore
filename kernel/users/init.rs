//! User-mode boot policy and acceptance suite.
//!
//! This program owns all policy that a microkernel must not own: it contains
//! the embedded program images, chooses an address-space layout, loads pages
//! through frame capabilities, grants capabilities to new tasks and starts
//! them. The kernel only provides address spaces, frames, tasks, IPC, IRQs and
//! revocation mechanisms.
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;
#[path = "elf_loader.rs"]
mod elf_loader;

use aista_abi::*;
use common::{exit, log, log_dec, syscall, syscall5};
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("init: panic\n");
    exit(99)
}

static CHILD_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/child.bin"));
static WAITER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/waiter.bin"));
static SPINNER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/spinner.bin"));
static ECHO_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/echo.bin"));
static PROBE_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/probe.bin"));
static NOTIFY_MASK_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/notify_mask.bin"));
static REPLIER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/replier.bin"));
static CALLER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/caller.bin"));
static CAP_RECEIVER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/cap_receiver.bin"));
static SHARED_FRAME_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/shared_frame.bin"));
static TLB_TOUCHER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/tlb_toucher.bin"));
static FRAME_SHARER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/frame_sharer.bin"));
static WAIT_CYCLER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/wait_cycler.bin"));
static UART_DRIVER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/uart_driver.bin"));
static UART_IRQ_DRIVER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/uart_irq_driver.bin"));
#[cfg(aista_uart_rx_suite)]
static UART_RX_DRIVER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/uart_rx_driver.bin"));
static AUDIT_SERVICE_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/audit_service.bin"));
static KV_SERVICE_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/kv_service.bin"));
static KV_CLIENT_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/kv_client.bin"));
static BLOB_SERVICE_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/blob_service.bin"));
static BLOB_CLIENT_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/blob_client.bin"));
static MEM_SERVICE_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/mem_service.bin"));
static RING_SERVICE_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/ring_service.bin"));
static RING_CLIENT_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/ring_client.bin"));
static REGISTRY_SERVICE_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/registry_service.bin"));
static UART_SERVICE_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/uart_service.bin"));
static SERVICE_CLIENT_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/service_client.bin"));
static ELF_DEMO_ELF: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/elf_demo.elf"));
#[cfg(aista_virtio_suite)]
static VIRTIO_BLK_DRIVER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/virtio_blk_driver.bin"));
static AFFINITY_PROBE_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/affinity_probe.bin"));
#[cfg(aista_random_suite)]
static FUZZ_WORKER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/fuzz_worker.bin"));
#[cfg(aista_bench_suite)]
static BENCH_IPC_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/bench_ipc.bin"));
#[cfg(aista_bench_suite)]
static BENCH_PARALLEL_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/bench_parallel.bin"));
#[cfg(aista_migrate_suite)]
static MIGRATOR_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/migrator.bin"));
#[cfg(aista_random_suite)]
static CHAOS_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/chaos.bin"));
#[cfg(aista_random_suite)]
static CAP_CHURN_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/cap_churn.bin"));
static SCHED_WORKER_IMG: &[u8] = include_bytes!(concat!(env!("AISTA_OUT"), "/sched_worker.bin"));

const AUTH: usize = 0;
const STRESS_ROUNDS: usize = 600;
const OWN_STACK_PAGES: usize = 4;
const SCHED_GUARDS: usize = 3;
const VA_DATA: usize = 0x6000_0000;
const VA_DATA2: usize = 0x6000_1000;
const VA_DATA3: usize = 0x6000_2000;
const PAGE: usize = 4096;

fn fail(what: &str) -> ! {
    log("init: FAILED ");
    log(what);
    log("\n");
    exit(1)
}

fn expect_eq(rc: isize, wanted: isize, what: &str) {
    if rc != wanted {
        log("init: FAILED ");
        log(what);
        log(" rc=");
        os_dec(rc as usize);
        log(" wanted=");
        os_dec(wanted as usize);
        log("\n");
        fail(what);
    }
}

fn must(rc: isize, what: &str) -> usize {
    if rc < 0 {
        log("init: FAILED ");
        log(what);
        log(" rc=");
        os_dec(rc as usize);
        log("\n");
        fail(what);
    }
    rc as usize
}

fn os_dec(value: usize) {
    log_dec(value);
}

fn done(what: &str) {
    log("init: ");
    log(what);
    log(" passed\n");
}

fn as_create() -> usize {
    must(syscall(SYS_AS_CREATE, AUTH, 0, 0, 0), "as create")
}
fn frame_alloc() -> usize {
    must(syscall(SYS_FRAME_ALLOC, AUTH, 0, 0, 0), "frame alloc")
}
fn map_page(as_h: usize, frame: usize, va: usize, prot: usize, what: &str) {
    expect_eq(
        syscall(SYS_MAP, as_h, frame, va, prot),
        0,
        what,
    );
}
fn delete_cap(handle: usize, what: &str) {
    expect_eq(syscall(SYS_CAP_DELETE, handle, 0, 0, 0), 0, what);
}

/// User-mode ELF-less loader: copy an embedded image byte range into frames,
/// map them into a fresh address space, provide a stack, then create the TCB.
/// This entire policy lives in U-mode; the kernel never sees an image format.
fn load_task(image: &[u8], arg: usize) -> (usize, usize) {
    let as_h = as_create();
    let tcb = load_into(as_h, image, arg);
    (as_h, tcb)
}

fn load_into(as_h: usize, image: &[u8], arg: usize) -> usize {
    let mut offset = 0usize;
    let mut va = CODE_BASE;
    while offset < image.len() {
        let remaining = image.len() - offset;
        let len = if remaining > PAGE { PAGE } else { remaining };
        let frame = frame_alloc();
        expect_eq(
            syscall(
                SYS_FRAME_WRITE,
                frame,
                image.as_ptr() as usize + offset,
                len,
                0,
            ),
            0,
            "frame write image",
        );
        map_page(
            as_h,
            frame,
            va,
            PROT_READ | PROT_EXEC,
            "map code page",
        );
        delete_cap(frame, "delete code frame cap");
        offset += len;
        va += PAGE;
    }
    for i in 0..OWN_STACK_PAGES {
        let frame = frame_alloc();
        map_page(
            as_h,
            frame,
            STACK_TOP - (i + 1) * PAGE,
            PROT_READ | PROT_WRITE,
            "map stack page",
        );
        delete_cap(frame, "delete stack frame cap");
    }
    must(
        syscall5(SYS_TASK_CREATE, AUTH, as_h, CODE_BASE, STACK_TOP, arg),
        "task create",
    )
}

fn start_task(tcb: usize, what: &str) {
    expect_eq(syscall(SYS_TASK_START, tcb, 0, 0, 0), 0, what);
}

fn wait_status(tcb: usize) -> u64 {
    let mut status = 0u64;
    expect_eq(
        syscall(
            SYS_TASK_WAIT,
            tcb,
            &mut status as *mut u64 as usize,
            0,
            0,
        ),
        0,
        "task wait",
    );
    status
}

fn cleanup_task(tcb: usize, as_h: usize) {
    delete_cap(tcb, "delete tcb cap");
    delete_cap(as_h, "delete as cap");
}

fn yield_times(n: usize) {
    for _ in 0..n {
        expect_eq(syscall(SYS_YIELD, 0, 0, 0, 0), 0, "yield");
    }
}

fn spawn(image: &[u8], arg: usize) -> (usize, usize) {
    let pair = load_task(image, arg);
    start_task(pair.1, "task start");
    pair
}

fn test_rights_and_echo() {
    // Every task starts with only its bootstrap capability; endpoints and all
    // other objects come from explicit creation/derivation/grant.
    let req = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "endpoint create");
    let rep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "endpoint create");
    let echo_recv = must(syscall(SYS_DERIVE, req, RIGHT_RECV, 0, 0), "derive recv");
    let echo_send = must(syscall(SYS_DERIVE, rep, RIGHT_SEND, 0, 0), "derive send");
    expect_eq(
        syscall(SYS_DERIVE, echo_recv, RIGHT_SEND, 0, 0),
        ERR_PERM,
        "derive extra rights must fail",
    );

    let probe_msg = [0u64; 4];
    expect_eq(
        syscall(SYS_SEND, echo_recv, probe_msg.as_ptr() as usize, 0, 0),
        ERR_PERM,
        "send-right enforcement",
    );
    expect_eq(
        syscall(SYS_RECV, echo_send, probe_msg.as_ptr() as usize, 0, 0),
        ERR_PERM,
        "recv-right enforcement",
    );
    log("init: capability rights enforced\n");

    expect_eq(
        syscall(SYS_SEND, req, 0x1000, 0, 0),
        ERR_FAULT,
        "unmapped send buffer",
    );
    expect_eq(
        syscall(SYS_RECV, rep, CODE_BASE, 0, 0),
        ERR_FAULT,
        "read-only receive buffer",
    );
    log("init: invalid pointers rejected\n");

    let (echo_as, echo) = load_task(ECHO_IMG, 0);
    // Install the receive-only cap at slot 0 and the send-only cap at slot 1.
    expect_eq(
        syscall(SYS_CAP_GRANT, echo, 0, echo_recv, RIGHT_RECV),
        0,
        "grant recv cap",
    );
    expect_eq(
        syscall(SYS_CAP_GRANT, echo, 1, echo_send, RIGHT_SEND),
        1,
        "grant send cap",
    );
    start_task(echo, "echo start");

    let mut sent = [[0u64; 4]; 3];
    for i in 0..3 {
        sent[i][0] = i as u64 + 1;
        sent[i][1] = 0x1000 + (i as u64) * 7;
        sent[i][2] = 0xDEAD_BEEF_0000_0000 | (i as u64);
        sent[i][3] = 0x5555_5555_0000_0000 | ((i as u64) << 8) | 0x3c;
    }
    for i in 0..3 {
        expect_eq(
            syscall(SYS_SEND, req, sent[i].as_ptr() as usize, 0, 0),
            0,
            "send request",
        );
    }
    for i in 0..3 {
        let mut got = [0u64; 4];
        expect_eq(
            syscall(SYS_RECV, rep, got.as_mut_ptr() as usize, 0, 0),
            0,
            "receive reply",
        );
        let m = sent[i];
        let expected = [
            m[0],
            m[1] ^ 0xFFFF_FFFF,
            m[2].wrapping_add(m[0]),
            m[3] ^ 0xa5a5_5a5a_a5a5_5a5a,
        ];
        if got != expected {
            fail("reply mismatch");
        }
        log("init: echo reply ");
        log_dec(i);
        log(" verified\n");
    }
    log("init: echo replies verified\n");

    let bye = [SHUTDOWN_MAGIC, 0, 0, 0];
    expect_eq(
        syscall(SYS_SEND, req, bye.as_ptr() as usize, 0, 0),
        0,
        "shutdown send",
    );
    let st = wait_status(echo);
    if st != 0 {
        fail("echo exit status");
    }
    cleanup_task(echo, echo_as);
    delete_cap(echo_recv, "delete echo_recv cap");
    delete_cap(echo_send, "delete echo_send cap");
    delete_cap(req, "delete req endpoint cap");
    delete_cap(rep, "delete rep endpoint cap");
}

fn test_capability_revoke_tree() {
    let ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "revoke test endpoint");
    let s1 = must(syscall(SYS_DERIVE, ep, RIGHT_SEND, 0, 0), "derive s1");
    let s2 = must(syscall(SYS_DERIVE, s1, RIGHT_SEND, 0, 0), "derive s2");
    let r1 = must(syscall(SYS_DERIVE, ep, RIGHT_RECV, 0, 0), "derive r1");

    expect_eq(syscall(SYS_REVOKE, s1, 0, 0, 0), 0, "revoke s1 subtree");
    expect_eq(
        syscall(SYS_SEND, s2, [0u64; 4].as_ptr() as usize, 0, 0),
        ERR_BADF,
        "revoked child cap must be invalid",
    );
    let msg = [0x11u64, 0x22, 0x33, 0x44];
    expect_eq(
        syscall(SYS_SEND, s1, msg.as_ptr() as usize, 0, 0),
        0,
        "revoke root cap must remain usable",
    );
    let mut got = [0u64; 4];
    expect_eq(
        syscall(SYS_RECV, r1, got.as_mut_ptr() as usize, 0, 0),
        0,
        "unrelated sibling cap must remain usable",
    );
    if got != msg {
        fail("revoke delivered message mismatch");
    }

    let s3 = must(syscall(SYS_DERIVE, s1, RIGHT_SEND, 0, 0), "derive s3");
    expect_eq(syscall(SYS_REVOKE, ep, 0, 0, 0), 0, "revoke ep subtree");
    expect_eq(
        syscall(SYS_SEND, s1, msg.as_ptr() as usize, 0, 0),
        ERR_BADF,
        "revoked s1 must be invalid",
    );
    expect_eq(
        syscall(SYS_SEND, s3, msg.as_ptr() as usize, 0, 0),
        ERR_BADF,
        "revoked transitive s3 must be invalid",
    );
    expect_eq(
        syscall(SYS_RECV, r1, got.as_mut_ptr() as usize, 0, 0),
        ERR_BADF,
        "revoked sibling r1 must be invalid",
    );
    // The cap on which revoke was invoked survives and still owns the object.
    expect_eq(
        syscall(SYS_SEND, ep, msg.as_ptr() as usize, 0, 0),
        0,
        "ep root remains usable",
    );
    expect_eq(
        syscall(SYS_RECV, ep, got.as_mut_ptr() as usize, 0, 0),
        0,
        "ep root can receive",
    );
    delete_cap(ep, "delete revoke endpoint");
    done("capability revoke tree");
}

fn get_accounting_info() -> AccountingInfo {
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
    expect_eq(
        syscall(
            SYS_ACCOUNTING_INFO,
            &mut info as *mut AccountingInfo as usize,
            ACCOUNTING_INFO_SIZE,
            0,
            0,
        ),
        0,
        "accounting info",
    );
    info
}

fn assert_accounting_eq(before: &AccountingInfo, after: &AccountingInfo, what: &str) {
    let before_active_arena = before.arena_pages_used.saturating_sub(before.banked_frames);
    let after_active_arena = after.arena_pages_used.saturating_sub(after.banked_frames);
    let before_active_frames = before.user_frames_used.saturating_sub(before.banked_frames);
    let after_active_frames = after.user_frames_used.saturating_sub(after.banked_frames);
    if before.tasks_used != after.tasks_used
        || before.endpoints_used != after.endpoints_used
        || before.notifications_used != after.notifications_used
        || before.as_used != after.as_used
        || before.replies_used != after.replies_used
        || before.mmios_used != after.mmios_used
        || before.untyped_used != after.untyped_used
        || before_active_arena != after_active_arena
        || before_active_frames != after_active_frames
        || before.pt_pages_used != after.pt_pages_used
        || before.untyped_pages_reserved != after.untyped_pages_reserved
    {
        fail(what);
    }
}

fn test_hardening_and_pt_reclaim() {
    let before = get_accounting_info();
    if before.abi_version != ABI_VERSION as u64 || before.kernel_static_bytes == 0 {
        fail("accounting info version or static bytes");
    }
    expect_eq(
        syscall(SYS_ACCOUNTING_INFO, 0x1000, ACCOUNTING_INFO_SIZE, 0, 0),
        ERR_FAULT,
        "accounting info bad ptr",
    );
    let mut dummy = before;
    expect_eq(
        syscall(
            SYS_ACCOUNTING_INFO,
            &mut dummy as *mut AccountingInfo as usize,
            ACCOUNTING_INFO_SIZE - 8,
            0,
            0,
        ),
        ERR_INVAL,
        "accounting info wrong size",
    );

    // Bootstrap root authority cannot be deleted.
    expect_eq(
        syscall(SYS_CAP_DELETE, AUTH, 0, 0, 0),
        ERR_PERM,
        "root authority delete rejected",
    );

    // W^X enforcement + empty intermediate page-table page reclamation on UNMAP.
    let as_h = as_create();
    let f = frame_alloc();
    expect_eq(
        syscall(
            SYS_MAP,
            as_h,
            f,
            VA_DATA,
            PROT_READ | PROT_WRITE | PROT_EXEC,
        ),
        ERR_INVAL,
        "W^X mapping rejected",
    );
    let mid = get_accounting_info();
    // Map at 0x1_0000_0000 (vpn2 = 4) so fresh L1 and L0 tables are allocated.
    const HIGH_VA: usize = 0x1_0000_0000;
    map_page(as_h, f, HIGH_VA, PROT_READ | PROT_WRITE, "map high VA");
    let mapped = get_accounting_info();
    if mapped.pt_pages_used != mid.pt_pages_used + 2 {
        fail("expected +2 page-table pages for high VA");
    }
    expect_eq(syscall(SYS_UNMAP, as_h, HIGH_VA, 0, 0), 0, "unmap high VA");
    let unmapped = get_accounting_info();
    if unmapped.pt_pages_used != mid.pt_pages_used {
        fail("empty L0/L1 page-table pages not reclaimed on unmap");
    }
    delete_cap(f, "delete hardening frame");
    delete_cap(as_h, "delete hardening AS");
    let after = get_accounting_info();
    assert_accounting_eq(&before, &after, "hardening and PT reclaim leaked resources");
    done("W^X enforcement, immutable root authority and eager empty page-table reclaim");
}

fn test_untyped_and_memory_service() {
    let before = get_accounting_info();
    // Invalid sizes / wrong authority rejected.
    expect_eq(
        syscall(SYS_UNTYPED_CREATE, AUTH, 0, 0, 0),
        ERR_INVAL,
        "untyped zero pages rejected",
    );
    expect_eq(
        syscall(SYS_UNTYPED_CREATE, AUTH, 65, 0, 0),
        ERR_INVAL,
        "untyped oversized rejected",
    );

    let ut = must(
        syscall(SYS_UNTYPED_CREATE, AUTH, 16, 0, 0),
        "untyped create 16",
    );
    let snap = get_accounting_info();
    if snap.untyped_used != before.untyped_used + 1
        || snap.untyped_pages_reserved != before.untyped_pages_reserved + 16
        || snap.arena_pages_used != before.arena_pages_used + 16
    {
        fail("untyped create accounting mismatch");
    }

    // Split child Untyped (6 pages) and retype Frame, AS, Endpoint, Notification.
    let child = must(
        syscall(SYS_UNTYPED_RETYPE, ut, OBJ_UNTYPED, 6, 0),
        "untyped split 6",
    );
    expect_eq(
        syscall(SYS_UNTYPED_RETYPE, child, OBJ_UNTYPED, 7, 0),
        ERR_NOMEM,
        "child untyped over-split rejected",
    );
    let uf = must(
        syscall(SYS_UNTYPED_RETYPE, child, OBJ_FRAME, 0, 0),
        "retype frame",
    );
    let uas = must(
        syscall(SYS_UNTYPED_RETYPE, child, OBJ_AS, 0, 0),
        "retype AS",
    );
    let uep1 = must(
        syscall(SYS_UNTYPED_RETYPE, child, OBJ_ENDPOINT, 0, 0),
        "retype ep 1",
    );
    let uep2 = must(
        syscall(SYS_UNTYPED_RETYPE, child, OBJ_ENDPOINT, 0, 0),
        "retype ep 2 from same slab",
    );
    let unot = must(
        syscall(SYS_UNTYPED_RETYPE, child, OBJ_NOTIFICATION, 0, 0),
        "retype notification",
    );
    // Remaining in child: 6 - 1(frame) - 2(AS) - 1(ep slab) - 1(notif slab) = 1 page.
    let uf2 = must(
        syscall(SYS_UNTYPED_RETYPE, child, OBJ_FRAME, 0, 0),
        "retype last page frame",
    );
    expect_eq(
        syscall(SYS_UNTYPED_RETYPE, child, OBJ_FRAME, 0, 0),
        ERR_NOMEM,
        "exhausted child untyped rejects frame retype",
    );
    // Exercise retyped objects.
    map_page(uas, uf, VA_DATA, PROT_READ | PROT_WRITE, "map untyped frame in untyped AS");
    let ping = [0x11u64, 0x22, 0x33, 0x44];
    let mut pong = [0u64; 4];
    expect_eq(syscall(SYS_SEND, uep1, ping.as_ptr() as usize, 0, 0), 0, "send on untyped ep");
    expect_eq(syscall(SYS_RECV, uep1, pong.as_mut_ptr() as usize, 0, 0), 0, "recv on untyped ep");
    if pong != ping {
        fail("untyped endpoint payload mismatch");
    }
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, unot, 0x9, 0, 0), 0, "signal untyped notif");
    let mut w = 0u64;
    expect_eq(syscall(SYS_NOTIFY_WAIT, unot, &mut w as *mut u64 as usize, 0, 0), 0, "wait untyped notif");
    if w != 0x9 {
        fail("untyped notification mismatch");
    }
    // Revoking parent ut revokes child untyped AND all objects carved from it.
    expect_eq(syscall(SYS_REVOKE, ut, 0, 0, 0), 0, "revoke untyped tree");
    expect_eq(syscall(SYS_CAP_DELETE, child, 0, 0, 0), ERR_BADF, "revoked child untyped gone");
    expect_eq(syscall(SYS_CAP_DELETE, uep2, 0, 0, 0), ERR_BADF, "revoked slab ep gone");
    expect_eq(syscall(SYS_CAP_DELETE, uf2, 0, 0, 0), ERR_BADF, "revoked retyped frame gone");
    delete_cap(ut, "delete parent untyped");
    let after_direct = get_accounting_info();
    assert_accounting_eq(&before, &after_direct, "untyped retype/revoke leaked pages or slabs");

    // U-mode Memory Service: give it ONLY an Untyped(8) cap and IPC channels
    // (no bootstrap authority), enforce quota=3 frames, and verify zero leaks.
    let mem_ut = must(syscall(SYS_UNTYPED_CREATE, AUTH, 8, 0, 0), "mem_service untyped");
    let svc_ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "mem_service rpc ep");
    let deliv_ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "mem_service delivery ep");
    let (ms_as, ms_tcb) = load_task(MEM_SERVICE_IMG, 3);
    expect_eq(syscall(SYS_CAP_GRANT, ms_tcb, 0, svc_ep, RIGHT_RECV), 0, "grant mem_svc recv");
    expect_eq(syscall(SYS_CAP_GRANT, ms_tcb, 1, mem_ut, RIGHT_RETYPE), 1, "grant mem_svc untyped");
    expect_eq(syscall(SYS_CAP_GRANT, ms_tcb, 2, deliv_ep, RIGHT_SEND), 2, "grant mem_svc delivery");
    // Drop init's untyped handle so mem_service is sole holder of the region.
    delete_cap(mem_ut, "drop init ref on mem_service untyped");
    start_task(ms_tcb, "start mem_service");

    const MEM_MAGIC: u64 = 0x4d45_4d53_5643_0001;
    let mut got_frames = [0usize; 3];
    for i in 0..3 {
        let req = [MEM_MAGIC, 1, 0, 0];
        let mut rep = [0u64; 4];
        expect_eq(syscall(SYS_CALL, svc_ep, req.as_ptr() as usize, rep.as_mut_ptr() as usize, 0), 0, "mem_svc alloc frame");
        if rep[0] != MEM_MAGIC || rep[1] != 0 {
            fail("mem_svc frame alloc reply");
        }
        let mut env = [0u64; 4];
        let slot = [30u16 + i as u16];
        expect_eq(syscall(SYS_RECV_CAPS, deliv_ep, env.as_mut_ptr() as usize, slot.as_ptr() as usize, 1), 1, "recv frame from mem_svc");
        got_frames[i] = must(syscall(SYS_CAP_RESOLVE, slot[0] as usize, 0, 0, 0), "resolve mem_svc frame");
        let val = 0xfeed_0000u64 + i as u64;
        expect_eq(syscall(SYS_FRAME_WRITE, got_frames[i], &val as *const u64 as usize, 8, 0), 0, "write mem_svc frame");
    }
    // 4th frame exceeds U-mode policy quota=3.
    let req_over = [MEM_MAGIC, 1, 0, 0];
    let mut rep_over = [0u64; 4];
    expect_eq(syscall(SYS_CALL, svc_ep, req_over.as_ptr() as usize, rep_over.as_mut_ptr() as usize, 0), 0, "mem_svc quota check");
    if rep_over[1] != 1 {
        fail("mem_svc did not enforce quota");
    }
    // Request an Untyped-backed Endpoint from mem_service.
    let req_ep = [MEM_MAGIC, 2, 0, 0];
    let mut rep_ep = [0u64; 4];
    expect_eq(syscall(SYS_CALL, svc_ep, req_ep.as_ptr() as usize, rep_ep.as_mut_ptr() as usize, 0), 0, "mem_svc alloc ep");
    if rep_ep[1] != 0 {
        fail("mem_svc ep alloc reply");
    }
    let mut env_ep = [0u64; 4];
    let slot_ep = [35u16];
    expect_eq(syscall(SYS_RECV_CAPS, deliv_ep, env_ep.as_mut_ptr() as usize, slot_ep.as_ptr() as usize, 1), 1, "recv ep from mem_svc");
    let uep = must(syscall(SYS_CAP_RESOLVE, 35, 0, 0, 0), "resolve mem_svc ep");
    expect_eq(syscall(SYS_SEND, uep, ping.as_ptr() as usize, 0, 0), 0, "send on mem_svc ep");
    expect_eq(syscall(SYS_RECV, uep, pong.as_mut_ptr() as usize, 0, 0), 0, "recv on mem_svc ep");
    if pong != ping {
        fail("mem_svc ep payload");
    }
    delete_cap(uep, "delete mem_svc ep");
    for i in 0..3 {
        delete_cap(got_frames[i], "delete mem_svc frame");
    }
    let req_bye = [MEM_MAGIC, 3, 0, 0];
    let mut rep_bye = [0u64; 4];
    expect_eq(syscall(SYS_CALL, svc_ep, req_bye.as_ptr() as usize, rep_bye.as_mut_ptr() as usize, 0), 0, "mem_svc shutdown");
    if wait_status(ms_tcb) != 0 {
        fail("mem_service exit status");
    }
    cleanup_task(ms_tcb, ms_as);
    delete_cap(deliv_ep, "delete mem_svc delivery ep");
    delete_cap(svc_ep, "delete mem_svc rpc ep");
    let after_svc = get_accounting_info();
    assert_accounting_eq(&before, &after_svc, "mem_service leaked untyped pages or objects");
    done("Untyped memory retype/split/revoke, U-mode Memory Service quota and zero-leak accounting");
}

fn test_zero_copy_multi_frame_ring() {
    let before = get_accounting_info();
    let ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "ring endpoint");
    let client_send = must(syscall(SYS_DERIVE, ep, RIGHT_SEND, 0, 0), "derive ring send");
    let ring_ut = must(syscall(SYS_UNTYPED_CREATE, AUTH, 8, 0, 0), "ring client untyped");

    let (svc_as, svc) = load_task(RING_SERVICE_IMG, 0);
    expect_eq(syscall(SYS_CAP_GRANT, svc, 0, ep, RIGHT_RECV), 0, "grant ring svc recv");
    expect_eq(
        syscall(SYS_CAP_GRANT, svc, 1, svc_as, RIGHT_MAP | RIGHT_UNMAP | RIGHT_PROTECT),
        1,
        "grant ring svc AS",
    );

    let (cli_as, cli) = load_task(RING_CLIENT_IMG, 0);
    expect_eq(syscall(SYS_CAP_GRANT, cli, 0, client_send, RIGHT_SEND), 0, "grant ring cli send");
    expect_eq(
        syscall(SYS_CAP_GRANT, cli, 1, cli_as, RIGHT_MAP | RIGHT_UNMAP | RIGHT_PROTECT),
        1,
        "grant ring cli AS",
    );
    expect_eq(syscall(SYS_CAP_GRANT, cli, 2, ring_ut, RIGHT_RETYPE), 2, "grant ring cli untyped");
    delete_cap(ring_ut, "drop init ref on ring untyped");

    start_task(svc, "start ring service");
    start_task(cli, "start ring client");
    if wait_status(cli) != 0 {
        fail("ring client failed");
    }
    if wait_status(svc) != 0 {
        fail("ring service failed");
    }
    cleanup_task(cli, cli_as);
    cleanup_task(svc, svc_as);
    delete_cap(client_send, "delete ring client send");
    delete_cap(ep, "delete ring endpoint");
    let after = get_accounting_info();
    assert_accounting_eq(&before, &after, "multi-frame ring leaked resources");
    done("multi-frame 32 KiB lock-free zero-copy shared ring across independent AS");
}

fn test_accounting_observation() {
    log("init: accounting observation begin\n");
    let rc = syscall(SYS_ACCOUNTING, 0, 0, 0, 0);
    assert!(rc > 0);
    let packed = rc as usize;
    let tasks = packed & 0xff;
    let endpoints = (packed >> 8) & 0xff;
    let notifications = (packed >> 16) & 0xff;
    let spaces = (packed >> 24) & 0xff;
    let frames = (packed >> 32) & 0xff;
    let arena = (packed >> 40) & 0xff;
    assert!(tasks >= 1 && tasks <= 16);
    assert!(endpoints <= 32 && notifications <= 32 && spaces >= 1 && spaces <= 24);
    assert!(frames <= arena && arena >= 1 && arena <= 512);
    assert_eq!(syscall5(SYS_ACCOUNTING, 0, 0, 0, 0, 1), ERR_INVAL);
    assert_eq!(syscall(SYS_ACCOUNTING, 0, 0, 0, 0), rc);
}

fn test_preemption_pair() {
    log("init: preemption pair begin\n");
    let a = spawn(SPINNER_IMG, 200_000_000);
    let b = spawn(SPINNER_IMG, 500_000);
    let sa = wait_status(a.1);
    let sb = wait_status(b.1);
    if sa != 0 || sb != 0 {
        fail("spinner exit status");
    }
    cleanup_task(b.1, b.0);
    cleanup_task(a.1, a.0);
    done("preemption pair");
}

fn test_task_affinity_contract() {
    let before = get_accounting_info();
    let boot_hart = syscall(SYS_HARTID, 0, 0, 0, 0) as usize;
    let boot_mask = 1usize << boot_hart;
    let (as_h, tcb) = load_task(AFFINITY_PROBE_IMG, boot_mask << 8);
    // Out-of-range bitmask and wrong capability kind must fail closed.
    expect_eq(
        syscall(SYS_TASK_AFFINITY, tcb, 1 << 4, 0, 0),
        ERR_INVAL,
        "affinity out-of-range mask rejected",
    );
    expect_eq(
        syscall(SYS_TASK_AFFINITY, AUTH, boot_mask, 0, 0),
        ERR_BADF,
        "affinity requires TCB capability",
    );
    expect_eq(
        syscall(SYS_TASK_AFFINITY, tcb, boot_mask, 0, 0),
        0,
        "pin probe to boot hart",
    );
    start_task(tcb, "start pinned affinity probe");
    if wait_status(tcb) != 0 {
        fail("pinned affinity probe ran on disallowed hart");
    }
    // Setting affinity on a dead TCB must return ERR_BADF.
    expect_eq(
        syscall(SYS_TASK_AFFINITY, tcb, 0, 0, 0),
        ERR_BADF,
        "affinity on dead TCB rejected",
    );
    cleanup_task(tcb, as_h);
    let after = get_accounting_info();
    assert_accounting_eq(&before, &after, "affinity test leaked resources");
    done("task hart affinity contract and pinned execution");
}

fn test_scheduler_policy() {
    log("init: scheduler policy begin\n");
    let nlow = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "sched low notify");
    let nhigh = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "sched high notify");
    let low = load_task(SCHED_WORKER_IMG, 0);
    let high = load_task(SCHED_WORKER_IMG, 0);
    // Occupy every possible other physical hart above low's priority. Without
    // these guards an idle hart could fairly execute the low task concurrently
    // on SMP even though the local priority scheduler prefers the high task.
    let guard_work: [usize; SCHED_GUARDS] = [20_000_000; SCHED_GUARDS];
    let mut guards = [(0usize, 0usize); SCHED_GUARDS];
    for i in 0..guards.len() {
        guards[i] = load_task(SCHED_WORKER_IMG, guard_work[i]);
        expect_eq(syscall(SYS_TASK_PRIORITY, guards[i].1, 4, 0, 0), 0, "set guard priority");
    }
    if syscall(SYS_CAP_GRANT, low.1, 0, nlow, RIGHT_NOTIFY) < 0 { fail("grant low notify"); }
    if syscall(SYS_CAP_GRANT, high.1, 0, nhigh, RIGHT_NOTIFY) < 0 { fail("grant high notify"); }
    expect_eq(syscall(SYS_TASK_PRIORITY, low.1, 0, 0, 0), 0, "set low priority");
    expect_eq(syscall(SYS_TASK_PRIORITY, high.1, 5, 0, 0), 0, "set high priority");
    expect_eq(syscall(SYS_TASK_PRIORITY, high.1, 8, 0, 0), ERR_INVAL, "priority range checked");
    expect_eq(syscall(SYS_TASK_PRIORITY, AUTH, 3, 0, 0), ERR_BADF, "priority needs TCB capability");
    expect_eq(syscall(SYS_SCHED_POLICY, AUTH, 2, 0, 0), ERR_INVAL, "sched policy range checked");
    expect_eq(syscall(SYS_SCHED_POLICY, low.0, 1, 0, 0), ERR_BADF, "sched policy needs authority");
    expect_eq(syscall(SYS_SCHED_POLICY, AUTH, 1, 0, 0), 0, "select fixed-priority policy");
    for i in 0..guards.len() {
        start_task(guards[i].1, "start guard-priority worker");
    }
    start_task(low.1, "start low-priority worker");
    start_task(high.1, "start high-priority worker");
    if wait_status(high.1) != 0 { fail("high-priority worker status"); }
    // Waking init from high's notification must let init run before low.
    // The low bit is still unset: under round-robin it would already be set.
    let mut word = 0u64;
    expect_eq(syscall(SYS_NOTIFY_POLL, nlow, &mut word as *mut u64 as usize, 1, 0), ERR_AGAIN, "lower-priority worker did not run before init resumed");
    if wait_status(low.1) != 0 { fail("low-priority worker status"); }
    expect_eq(syscall(SYS_NOTIFY_POLL, nlow, &mut word as *mut u64 as usize, 1, 0), 0, "low-priority worker ran after init observed ordering");
    if word != 1 { fail("low-priority notification payload"); }
    for i in 0..guards.len() {
        if wait_status(guards[i].1) != 0 { fail("guard-priority worker status"); }
        cleanup_task(guards[i].1, guards[i].0);
    }
    cleanup_task(high.1, high.0);
    cleanup_task(low.1, low.0);
    delete_cap(nhigh, "delete high notify");
    delete_cap(nlow, "delete low notify");
    expect_eq(syscall(SYS_SCHED_POLICY, AUTH, 0, 0, 0), 0, "restore round-robin policy");
    done("selectable round-robin/fixed-priority scheduling policy");
}

fn test_fault_probes() {
    let p0 = spawn(PROBE_IMG, 0);
    let p1 = spawn(PROBE_IMG, 1);
    let s0 = wait_status(p0.1);
    let s1 = wait_status(p1.1);
    let low0 = (s0 & 0xffff_ffff) as usize;
    let low1 = (s1 & 0xffff_ffff) as usize;
    if status_kind(s0) != STATUS_FAULTED || low0 != 13 {
        fail("probe0 load fault status");
    }
    if status_kind(s1) != STATUS_FAULTED || low1 != 15 {
        fail("probe1 store fault status");
    }
    // A dead TCB with a parent cap is a zombie: wait is repeatable.
    let again = wait_status(p0.1);
    if again != s0 {
        fail("zombie wait status changed");
    }
    cleanup_task(p0.1, p0.0);
    cleanup_task(p1.1, p1.0);
    done("fault isolation and zombie status");
}

fn test_task_lifecycle() {
    let c = load_task(CHILD_IMG, 42);
    start_task(c.1, "child start");
    let st = wait_status(c.1);
    if st != status_exit(42) {
        fail("child exit code/status");
    }
    if wait_status(c.1) != st {
        fail("second wait on exited zombie");
    }
    cleanup_task(c.1, c.0);
    done("child exit and wait");

    let n = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "kill notif");
    let w = load_task(WAITER_IMG, 0);
    expect_eq(
        syscall(SYS_CAP_GRANT, w.1, 0, n, RIGHT_WAIT),
        0,
        "grant waiter cap",
    );
    start_task(w.1, "waiter start");
    yield_times(100);
    expect_eq(syscall(SYS_TASK_KILL, w.1, 0, 0, 0), 0, "kill blocked waiter");
    let st = wait_status(w.1);
    if status_kind(st) != STATUS_KILLED {
        fail("blocked waiter kill status");
    }
    cleanup_task(w.1, w.0);
    delete_cap(n, "delete kill notif");
    done("blocked task kill");

    let s = load_task(SPINNER_IMG, 300_000_000);
    start_task(s.1, "kill spinner start");
    yield_times(3);
    expect_eq(syscall(SYS_TASK_KILL, s.1, 0, 0, 0), 0, "kill running spinner");
    let st = wait_status(s.1);
    if status_kind(st) != STATUS_KILLED {
        fail("running spinner kill status");
    }
    cleanup_task(s.1, s.0);
    done("running task kill");
}

fn test_notifications_and_cross_task_revoke() {
    let n = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "notify create");
    expect_eq(
        syscall(SYS_NOTIFY_SIGNAL, n, 0, 0, 0),
        ERR_INVAL,
        "zero bits signal",
    );
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, n, 0x5, 0, 0), 0, "signal bits 5");
    let mut word = 0u64;
    expect_eq(
        syscall(SYS_NOTIFY_WAIT, n, &mut word as *mut u64 as usize, 0, 0),
        0,
        "nonblocking wait of pending word",
    );
    if word != 0x5 {
        fail("notification word mismatch");
    }
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, n, 0x2, 0, 0), 0, "signal bits 2");
    expect_eq(
        syscall(SYS_NOTIFY_WAIT, n, &mut word as *mut u64 as usize, 0, 0),
        0,
        "second wait",
    );
    if word != 0x2 {
        fail("second notification word mismatch");
    }
    delete_cap(n, "delete pure notif");

    // Blocking receiver: wait until the waiter is parked, then signal it.
    let n = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "notify create 2");
    let w = load_task(WAITER_IMG, 0);
    expect_eq(
        syscall(SYS_CAP_GRANT, w.1, 0, n, RIGHT_WAIT),
        0,
        "grant notification wait cap",
    );
    start_task(w.1, "notify waiter start");
    yield_times(50);
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, n, 0x10, 0, 0), 0, "wake waiter");
    let st = wait_status(w.1);
    if st != 0 {
        fail("notify waiter exit status");
    }
    cleanup_task(w.1, w.0);
    delete_cap(n, "delete notify 2");
    done("notifications");

    // Revoke across tasks. If the waiter already blocked, its wait reference
    // keeps the notification alive and the signal wakes it; if it has not yet
    // entered the syscall, its first lookup must fail immediately. The waiter
    // accepts both valid interleavings and either way verifies ERR_BADF.
    let n = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "revoke notif");
    let w = load_task(WAITER_IMG, 1);
    expect_eq(
        syscall(SYS_CAP_GRANT, w.1, 0, n, RIGHT_WAIT),
        0,
        "grant revocable waiter cap",
    );
    start_task(w.1, "revocable waiter start");
    yield_times(50);
    expect_eq(syscall(SYS_REVOKE, n, 0, 0, 0), 0, "revoke across tasks");
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, n, 0x20, 0, 0), 0, "signal after revoke");
    let st = wait_status(w.1);
    if st != 0 {
        fail("revoked waiter exit status");
    }
    cleanup_task(w.1, w.0);
    delete_cap(n, "delete revoke notif");
    done("cross-task revoke");
}

fn test_memory_and_reclaim() {
    let as1 = as_create();
    let as2 = as_create();
    let f = frame_alloc();
    let mut pattern = [0u8; 64];
    for i in 0..pattern.len() {
        pattern[i] = (i as u8).wrapping_mul(7).wrapping_add(3);
    }
    expect_eq(
        syscall(SYS_FRAME_WRITE, f, pattern.as_ptr() as usize, pattern.len(), 0),
        0,
        "frame write pattern",
    );
    expect_eq(
        syscall(SYS_FRAME_WRITE, f, pattern.as_ptr() as usize, 1, PAGE),
        ERR_INVAL,
        "frame write past end",
    );
    expect_eq(
        syscall(SYS_FRAME_WRITE, f, 0x1000, 8, 0),
        ERR_FAULT,
        "frame write invalid user source",
    );

    let fro = must(syscall(SYS_DERIVE, f, RIGHT_READ, 0, 0), "derive read-only frame");
    expect_eq(
        syscall(SYS_MAP, as1, fro, VA_DATA, PROT_READ | PROT_WRITE),
        ERR_PERM,
        "read-only frame cap cannot map writable",
    );
    expect_eq(
        syscall(SYS_MAP, as1, f, VA_DATA, 0),
        ERR_INVAL,
        "empty protection must fail",
    );
    map_page(as1, f, VA_DATA, PROT_READ | PROT_WRITE, "map data1");
    expect_eq(
        syscall(SYS_MAP, as1, f, VA_DATA, PROT_READ),
        ERR_INVAL,
        "duplicate mapping must fail",
    );
    expect_eq(
        syscall(SYS_MAP, as1, f, 0x8000_0000, PROT_READ),
        ERR_INVAL,
        "kernel area map must fail",
    );
    expect_eq(
        syscall(SYS_MAP, as1, f, VA_DATA + 1, PROT_READ),
        ERR_INVAL,
        "unaligned map must fail",
    );
    map_page(as1, f, VA_DATA2, PROT_READ, "map data2");
    map_page(as2, f, VA_DATA3, PROT_READ | PROT_WRITE, "map data3");

    expect_eq(syscall(SYS_UNMAP, as1, VA_DATA2, 0, 0), 0, "unmap data2");
    expect_eq(
        syscall(SYS_UNMAP, as1, VA_DATA2, 0, 0),
        ERR_NOENT,
        "double unmap must fail",
    );
    expect_eq(
        syscall(SYS_PROTECT, as1, VA_DATA, PROT_READ, 0),
        0,
        "protect RW to R",
    );
    expect_eq(
        syscall(SYS_PROTECT, as1, VA_DATA, PROT_READ | PROT_WRITE, 0),
        ERR_PERM,
        "protect cannot regain W",
    );
    expect_eq(
        syscall(SYS_PROTECT, as1, VA_DATA, PROT_READ | PROT_EXEC, 0),
        ERR_PERM,
        "protect cannot add X",
    );
    expect_eq(
        syscall(SYS_PROTECT, as1, VA_DATA, 0, 0),
        ERR_INVAL,
        "protect to empty must fail",
    );
    expect_eq(syscall(SYS_UNMAP, as1, VA_DATA, 0, 0), 0, "unmap data1");
    delete_cap(fro, "delete read-only frame cap");
    delete_cap(f, "delete frame cap");
    // Dropping the AS caps destroys page tables and releases VA_DATA3's frame.
    delete_cap(as1, "delete as1");
    delete_cap(as2, "delete as2");

    // 600 rounds exceed the 512-page physical arena: every kind of resource
    // must be recycled or the allocator would run out before the loop ends.
    for _ in 0..STRESS_ROUNDS {
        let a = as_create();
        delete_cap(a, "stress delete as");
    }
    let st_as = as_create();
    for _ in 0..STRESS_ROUNDS {
        let fr = frame_alloc();
        map_page(st_as, fr, VA_DATA, PROT_READ | PROT_WRITE, "stress map");
        expect_eq(syscall(SYS_UNMAP, st_as, VA_DATA, 0, 0), 0, "stress unmap");
        delete_cap(fr, "stress delete frame cap");
    }
    delete_cap(st_as, "stress delete as");
    for _ in 0..STRESS_ROUNDS {
        let (as_h, tcb) = load_task(CHILD_IMG, 0);
        start_task(tcb, "stress task start");
        if wait_status(tcb) != 0 {
            fail("stress child status");
        }
        cleanup_task(tcb, as_h);
    }
    done("memory, frames and task lifecycle reclaim");
}

fn test_notification_masks_and_multi_waiter() {
    let n = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "mask notif create");
    let mut word = 0u64;
    expect_eq(
        syscall(SYS_NOTIFY_SIGNAL, n, 0x3, 0, 0), 0, "signal mask bits");
    expect_eq(
        syscall(SYS_NOTIFY_WAIT_MASK, n, &mut word as *mut u64 as usize, 0, 1),
        ERR_INVAL,
        "zero waiter mask rejected",
    );
    expect_eq(
        syscall(SYS_NOTIFY_WAIT_MASK, n, &mut word as *mut u64 as usize, 0x2, 1),
        0,
        "nonblocking masked wait consumes matching bits",
    );
    if word != 0x2 {
        fail("masked wait returned wrong bits");
    }
    expect_eq(
        syscall(SYS_NOTIFY_POLL, n, &mut word as *mut u64 as usize, 0x2, 0),
        ERR_AGAIN,
        "unrelated bits remain pending",
    );
    expect_eq(
        syscall(SYS_NOTIFY_POLL, n, &mut word as *mut u64 as usize, 0x1, 1),
        ERR_INVAL,
        "poll flags reserved bits rejected",
    );
    expect_eq(
        syscall(SYS_NOTIFY_WAIT_MASK, n, &mut word as *mut u64 as usize, 0x1, 2),
        ERR_INVAL,
        "blocking flags reserved bits rejected",
    );
    expect_eq(
        syscall(SYS_NOTIFY_POLL, n, &mut word as *mut u64 as usize, 0x1, 0),
        0,
        "poll consumes remaining bit",
    );
    if word != 0x1 {
        fail("poll returned wrong word");
    }

    // Two blocked waiters request disjoint masks. One signal carrying both
    // masks must wake and satisfy both without losing either bit.
    let w0 = load_task(NOTIFY_MASK_IMG, 0x3);
    let w1 = load_task(NOTIFY_MASK_IMG, 0xc);
    expect_eq(syscall(SYS_CAP_GRANT, w0.1, 0, n, RIGHT_WAIT), 0, "grant mask waiter 0");
    expect_eq(syscall(SYS_CAP_GRANT, w1.1, 0, n, RIGHT_WAIT), 0, "grant mask waiter 1");
    start_task(w0.1, "start mask waiter 0");
    start_task(w1.1, "start mask waiter 1");
    yield_times(80);
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, n, 0xf, 0, 0), 0, "signal both masks");
    if wait_status(w0.1) != 0 || wait_status(w1.1) != 0 {
        fail("masked notification waiter status");
    }
    cleanup_task(w0.1, w0.0);
    cleanup_task(w1.1, w1.0);
    delete_cap(n, "delete mask notif");
    done("notification masks, poll and multiple masked waiters");
}

fn test_irq_bookkeeping() {
    // QEMU virt UART0 is PLIC source 10. This checks allocation/exclusivity
    // and that the IRQ notification can be acknowledged; actual device
    // activity is a driver concern outside this headless smoke test.
    let irq = must(syscall(SYS_IRQ_CREATE, AUTH, 10, 0, 0), "irq create");
    expect_eq(
        syscall(SYS_IRQ_CREATE, AUTH, 10, 0, 0),
        ERR_BUSY,
        "duplicate irq binding",
    );
    expect_eq(
        syscall(SYS_IRQ_CREATE, AUTH, 0, 0, 0),
        ERR_INVAL,
        "irq 0 is reserved",
    );
    expect_eq(syscall(SYS_NOTIFY_ACK, irq, 0, 0, 0), 0, "ack irq notification");
    let n = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "plain notif for ack");
    expect_eq(
        syscall(SYS_NOTIFY_ACK, n, 0, 0, 0),
        ERR_INVAL,
        "ack on non-IRQ notification",
    );
    delete_cap(n, "delete plain notif");
    delete_cap(irq, "delete irq notification");
    done("irq delegation bookkeeping");
}

fn test_call_and_one_shot_reply() {
    let ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "call endpoint");
    let mut request = [7u64, 0x1122_3344_5566_7788, 0x0f0f_f0f0_aaaa_5555, 0];
    let mut answer = [0u64; 4];

    let normal = load_task(REPLIER_IMG, 3);
    expect_eq(
        syscall(SYS_CAP_GRANT, normal.1, 0, ep, RIGHT_RECV),
        0,
        "grant replier receive",
    );
    start_task(normal.1, "start replier");
    // One server, one endpoint, three sequential round trips. The server's
    // Reply capability is installed and consumed afresh on every request.
    for round in 0..3usize {
        request[0] = 7 + round as u64;
        request[2] = 0x0f0f_f0f0_aaaa_5555u64.wrapping_add(round as u64);
        answer = [0u64; 4];
        let rc = syscall(
            SYS_CALL,
            ep,
            request.as_mut_ptr() as usize,
            answer.as_mut_ptr() as usize,
            0,
        );
        expect_eq(rc, 0, "synchronous call returns after reply");
        if answer[0] != 8 + round as u64 || answer[1] != 0x5245_504c_594f_4b31
            || answer[2] != (request[2] ^ 0x55aa_55aa_1234_5678)
        {
            fail("multi-round call reply payload mismatch");
        }
    }
    if wait_status(normal.1) != 0 {
        fail("replier rejected forged or replayed reply");
    }
    cleanup_task(normal.1, normal.0);

    // Server receives then dies holding the only Reply capability. The
    // blocked caller must be released with ERR_NOENT, not remain blocked.
    let abandon = load_task(REPLIER_IMG, 1);
    expect_eq(
        syscall(SYS_CAP_GRANT, abandon.1, 0, ep, RIGHT_RECV),
        0,
        "grant abandoning replier",
    );
    start_task(abandon.1, "start abandoning replier");
    let rc = syscall(
        SYS_CALL,
        ep,
        request.as_mut_ptr() as usize,
        answer.as_mut_ptr() as usize,
        0,
    );
    expect_eq(rc, ERR_NOENT, "server death wakes caller with ERR_NOENT");
    if wait_status(abandon.1) != 0 {
        fail("abandoning replier status");
    }
    cleanup_task(abandon.1, abandon.0);

    // Cancellation while blocked in CALL: kill the caller after its request
    // is queued, then let the server receive. Reply must consume its
    // capability with ERR_NOENT and never touch the dead caller.
    let gate = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "cancel gate");
    let client = load_task(CALLER_IMG, 0x1234);
    let server = load_task(REPLIER_IMG, 2);
    expect_eq(syscall(SYS_CAP_GRANT, client.1, 0, ep, RIGHT_SEND), 0, "grant caller send");
    expect_eq(syscall(SYS_CAP_GRANT, server.1, 0, ep, RIGHT_RECV), 0, "grant cancel server recv");
    expect_eq(syscall(SYS_CAP_GRANT, server.1, 1, gate, RIGHT_WAIT | RIGHT_NOTIFY), 1, "grant cancel gate returns installed slot");
    start_task(client.1, "start blocking caller");
    start_task(server.1, "start cancel server");
    // The server signals only after receiving the queued CALL. This removes
    // the former sleep/guess race where init could kill a caller that had not
    // yet entered the kernel on a busy hart.
    let mut word = 0u64;
    expect_eq(syscall(SYS_NOTIFY_WAIT, gate, &mut word as *mut u64 as usize, 1, 0), 0, "wait server received queued call");
    if word != 1 { fail("cancel server receive witness"); }
    expect_eq(syscall(SYS_TASK_KILL, client.1, 0, 0, 0), 0, "kill blocked caller");
    if wait_status(client.1) != (2u64 << STATUS_KIND_SHIFT) {
        fail("killed caller status is not KILLED");
    }
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, gate, 2, 0, 0), 0, "release cancel server");
    if wait_status(server.1) != 0 {
        fail("server reply after caller death did not consume with ERR_NOENT");
    }
    cleanup_task(client.1, client.0);
    cleanup_task(server.1, server.0);
    delete_cap(gate, "delete cancel gate");
    delete_cap(ep, "delete call endpoint");
    done("call, one-shot reply, forged/replayed reply, server death and caller cancel, 3 rounds");
}

fn test_message_capability_transfer() {
    log("caps init hart=");
    os_dec(syscall(SYS_HARTID, 0, 0, 0, 0) as usize);
    log("\n");
    let mut msg = [0x4341_5053_4d53_4731u64, 0, 0, 0];
    let ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "caps endpoint");
    let recv0 = load_task(CAP_RECEIVER_IMG, 0);
    expect_eq(syscall(SYS_CAP_GRANT, recv0.1, 0, ep, RIGHT_RECV), 0, "grant caps receiver 0");
    let n1 = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "caps notify 1");
    let handles = [n1 as u64];
    expect_eq(syscall(SYS_CAP_SEND_TAGGED, ep, msg.as_ptr() as usize, handles.as_ptr() as usize, 1), 0, "send one cap");
    // Moving, not copying: the sender's slot is invalid immediately.
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, n1, 1, 0, 0), ERR_BADF, "moved cap leaves sender");
    start_task(recv0.1, "start caps receiver 0");
    if wait_status(recv0.1) != 0 {
        fail("receiver did not exercise transferred notification capability");
    }
    cleanup_task(recv0.1, recv0.0);
    delete_cap(ep, "delete caps endpoint 0");

    // Two capabilities with invalid/duplicate/occupied/wrong-count/faulting
    // receive attempts, followed by exact successful installation.
    msg = [0u64, 0, 0, 0xfeed_face_cafe_beef];
    let ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "caps pair endpoint");
    let recv1 = load_task(CAP_RECEIVER_IMG, 1);
    expect_eq(syscall(SYS_CAP_GRANT, recv1.1, 0, ep, RIGHT_RECV), 0, "grant caps receiver 1");
    let n2 = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "caps notify 2");
    let n3 = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "caps notify 3");
    let pair = [n2 as u64, n3 as u64];
    expect_eq(syscall(SYS_CAP_SEND_TAGGED, ep, msg.as_ptr() as usize, pair.as_ptr() as usize, 2), 0, "send two caps");
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, n2, 1, 0, 0), ERR_BADF, "first moved cap gone");
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, n3, 1, 0, 0), ERR_BADF, "second moved cap gone");
    start_task(recv1.1, "start caps receiver 1");
    if wait_status(recv1.1) != 0 {
        fail("receiver atomic failure matrix failed");
    }
    cleanup_task(recv1.1, recv1.0);
    delete_cap(ep, "delete caps pair endpoint");

    // Sender-side: full queue is rejected without moving caps; invalid or
    // duplicate source leaves the valid source intact; non-leaf source is
    // rejected to preserve revocation parent links.
    let ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "caps errors endpoint");
    msg = [0x1111_2222_3333_4444u64, 0, 0, 0];
    expect_eq(syscall(SYS_SEND, ep, msg.as_ptr() as usize, 0, 0), 0, "fill caps queue 1");
    expect_eq(syscall(SYS_SEND, ep, msg.as_ptr() as usize, 0, 0), 0, "fill caps queue 2");
    let n4 = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "caps notify 4");
    let one = [n4 as u64];
    expect_eq(syscall(SYS_CAP_SEND_TAGGED, ep, msg.as_ptr() as usize, one.as_ptr() as usize, 1), ERR_AGAIN, "full queue rejects cap send");
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, n4, 1, 0, 0), 0, "cap survives full queue");
    let mut word = 0u64;
    expect_eq(syscall(SYS_NOTIFY_WAIT, n4, &mut word as *mut u64 as usize, 1, 0), 0, "cap wait after full queue");
    if word != 1 { fail("cap bit after full queue"); }
    let mut drain = [0u64; 4];
    expect_eq(syscall(SYS_RECV, ep, drain.as_mut_ptr() as usize, 0, 0), 0, "drain plain 1");
    expect_eq(syscall(SYS_RECV, ep, drain.as_mut_ptr() as usize, 0, 0), 0, "drain plain 2");
    let bad = [n4 as u64, 63u64];
    expect_eq(syscall(SYS_CAP_SEND_TAGGED, ep, msg.as_ptr() as usize, bad.as_ptr() as usize, 2), ERR_BADF, "invalid second source rolls back first");
    let twice = [n4 as u64, n4 as u64];
    expect_eq(syscall(SYS_CAP_SEND_TAGGED, ep, msg.as_ptr() as usize, twice.as_ptr() as usize, 2), ERR_INVAL, "duplicate source rejected");
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, n4, 2, 0, 0), 0, "cap survives invalid sends");
    expect_eq(syscall(SYS_NOTIFY_WAIT, n4, &mut word as *mut u64 as usize, 2, 0), 0, "cap wait after invalid sends");
    if word != 2 { fail("cap bit after invalid sends"); }
    let child = must(syscall(SYS_DERIVE, n4, RIGHT_WAIT, 0, 0), "derive child cap");
    expect_eq(syscall(SYS_CAP_SEND_TAGGED, ep, msg.as_ptr() as usize, one.as_ptr() as usize, 1), ERR_BADF, "non-leaf capability not transferred");
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, n4, 4, 0, 0), 0, "parent survives leaf rejection");
    expect_eq(syscall(SYS_NOTIFY_WAIT, n4, &mut word as *mut u64 as usize, 4, 0), 0, "parent wait after leaf rejection");
    if word != 4 { fail("parent bit after leaf rejection"); }
    delete_cap(child, "delete derived child");
    delete_cap(n4, "delete caps notify 4");
    delete_cap(ep, "delete caps errors endpoint");

    // Endpoint destruction with a capability still in transit releases its
    // references without leaking or leaving the notification usable.
    let ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "caps discard endpoint");
    let n5 = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "caps notify 5");
    let last = [n5 as u64];
    expect_eq(syscall(SYS_CAP_SEND_TAGGED, ep, msg.as_ptr() as usize, last.as_ptr() as usize, 1), 0, "queue cap for discard");
    delete_cap(ep, "delete endpoint with cap in transit");
    done("capability transfer move, atomic receive failures, rollback and discard");
}

fn test_shared_frame_zero_copy() {
    let rw = PROT_READ | PROT_WRITE;
    let f = frame_alloc();
    let pair = load_task(SHARED_FRAME_IMG, 0);
    // Service gets its own AS handle in slot 1 and a derived frame capability
    // in slot 2. init retains the original frame capability.
    expect_eq(syscall(SYS_CAP_GRANT, pair.1, 1, pair.0, RIGHT_MAP | RIGHT_UNMAP | RIGHT_PROTECT), 1, "grant own as to shared frame task at slot 1");
    expect_eq(syscall(SYS_CAP_GRANT, pair.1, 2, f, rw), 2, "grant frame to shared frame task at slot 2");
    start_task(pair.1, "start shared frame task");
    if wait_status(pair.1) != 0 {
        fail("shared frame aliases, protect downgrade, unmap and remap failed");
    }
    // The task's exit unmapped its aliases, but init's frame capability still
    // owns the frame and can write it through the kernel copy path.
    let value = 0x1234_5678_9abc_def0u64;
    expect_eq(syscall(SYS_FRAME_WRITE, f, &value as *const u64 as usize, 8, 0), 0, "frame survives task exit");
    cleanup_task(pair.1, pair.0);
    delete_cap(f, "delete shared frame");
    done("shared frame zero-copy aliases, read-only downgrade, unmap/remap and lifetime");
}

fn test_targeted_stale_tlb() {
    const VA_TOUCH: usize = 0x5000_0000;
    // Case 1: remote hart holds a writable translation, init downgrades the
    // PTE to read-only. The very next user store must fault instead of using
    // a stale writable TLB entry.
    let f = frame_alloc();
    let pair = load_task(TLB_TOUCHER_IMG, 0);
    map_page(pair.0, f, VA_TOUCH, PROT_READ | PROT_WRITE, "map toucher write");
    let gate = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "tlb protect gate");
    expect_eq(syscall(SYS_CAP_GRANT, pair.1, 0, gate, RIGHT_NOTIFY), 0, "grant tlb protect gate");
    start_task(pair.1, "start tlb write toucher");
    let mut word = 0u64;
    expect_eq(syscall(SYS_NOTIFY_WAIT, gate, &mut word as *mut u64 as usize, 1, 0), 0, "wait tlb write ready");
    if word != 1 { fail("tlb write ready bit"); }
    expect_eq(syscall(SYS_PROTECT, pair.0, VA_TOUCH, PROT_READ, 0), 0, "downgrade actively used remote mapping");
    let st = wait_status(pair.1);
    if st >> STATUS_KIND_SHIFT != 1 {
        fail("store after remote protect downgrade did not fault");
    }
    cleanup_task(pair.1, pair.0);
    delete_cap(gate, "delete tlb protect gate");
    delete_cap(f, "delete tlb protect frame");

    // Case 2: remote hart continuously reads a valid mapping. After init
    // unmaps it and retires the shootdown, the next load must fault before
    // the frame capability is released back to the allocator.
    let f = frame_alloc();
    let pair = load_task(TLB_TOUCHER_IMG, 1);
    map_page(pair.0, f, VA_TOUCH, PROT_READ | PROT_WRITE, "map toucher read");
    let gate = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "tlb unmap gate");
    expect_eq(syscall(SYS_CAP_GRANT, pair.1, 0, gate, RIGHT_NOTIFY), 0, "grant tlb unmap gate");
    start_task(pair.1, "start tlb read toucher");
    expect_eq(syscall(SYS_NOTIFY_WAIT, gate, &mut word as *mut u64 as usize, 1, 0), 0, "wait tlb read ready");
    if word != 1 { fail("tlb read ready bit"); }
    expect_eq(syscall(SYS_UNMAP, pair.0, VA_TOUCH, 0, 0), 0, "unmap actively used remote mapping");
    let st = wait_status(pair.1);
    if st >> STATUS_KIND_SHIFT != 1 {
        fail("load after remote unmap did not fault");
    }
    cleanup_task(pair.1, pair.0);
    delete_cap(gate, "delete tlb unmap gate");
    delete_cap(f, "delete tlb unmap frame");

    // Case 3: two independent address spaces alias one physical frame. Removing
    // write permission from only the writer's PTE must invalidate that writer's
    // TLB without disturbing the reader's still-valid read-only usage. This
    // catches an implementation that merely changes PTE bits or flushes only
    // the caller, leaving a writable shared alias cached on the writer hart.
    let f = frame_alloc();
    let writer = load_task(TLB_TOUCHER_IMG, 0);
    let reader = load_task(TLB_TOUCHER_IMG, 1);
    map_page(writer.0, f, VA_TOUCH, PROT_READ | PROT_WRITE, "map shared-alias writer");
    map_page(reader.0, f, VA_TOUCH, PROT_READ | PROT_WRITE, "map shared-alias reader");
    let wg = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "tlb alias writer gate");
    let rg = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "tlb alias reader gate");
    expect_eq(syscall(SYS_CAP_GRANT, writer.1, 0, wg, RIGHT_NOTIFY), 0, "grant alias writer gate");
    expect_eq(syscall(SYS_CAP_GRANT, reader.1, 0, rg, RIGHT_NOTIFY), 0, "grant alias reader gate");
    start_task(writer.1, "start shared-alias writer");
    expect_eq(syscall(SYS_NOTIFY_WAIT, wg, &mut word as *mut u64 as usize, 1, 0), 0, "wait shared-alias writer ready");
    if word != 1 { fail("shared-alias writer ready bit"); }
    start_task(reader.1, "start shared-alias reader");
    expect_eq(syscall(SYS_NOTIFY_WAIT, rg, &mut word as *mut u64 as usize, 1, 0), 0, "wait shared-alias reader ready");
    if word != 1 { fail("shared-alias reader ready bit"); }
    expect_eq(syscall(SYS_PROTECT, writer.0, VA_TOUCH, PROT_READ, 0), 0, "downgrade one shared alias");
    let st = wait_status(writer.1);
    if status_kind(st) != STATUS_FAULTED || (st & 0xffff_ffff) != 15 {
        fail("writer alias did not take a store page fault after shootdown");
    }
    // The other AS kept a writable PTE; its reader remains schedulable and
    // must be killable normally without being faulted by the writer's downgrade.
    expect_eq(syscall(SYS_TASK_KILL, reader.1, 0, 0, 0), 0, "kill surviving shared-alias reader");
    if wait_status(reader.1) != status_killed() {
        fail("reader was disturbed by writer-only downgrade");
    }
    cleanup_task(writer.1, writer.0);
    cleanup_task(reader.1, reader.0);
    delete_cap(rg, "delete tlb alias reader gate");
    delete_cap(wg, "delete tlb alias writer gate");
    delete_cap(f, "delete tlb alias frame");

    // Case 4: the task owns the only AS capability after init drops its handle
    // while the task is actively reading. The TCB reference must keep both AS
    // and its pinned frame alive; killing the task retires the AS, but init's
    // frame capability must still pin the frame for a fresh AS mapping.
    let f = frame_alloc();
    let pair = load_task(TLB_TOUCHER_IMG, 1);
    map_page(pair.0, f, VA_TOUCH, PROT_READ | PROT_WRITE, "map as-drop reader");
    let gate = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "tlb as-drop gate");
    expect_eq(syscall(SYS_CAP_GRANT, pair.1, 0, gate, RIGHT_NOTIFY), 0, "grant as-drop gate");
    start_task(pair.1, "start as-drop reader");
    expect_eq(syscall(SYS_NOTIFY_WAIT, gate, &mut word as *mut u64 as usize, 1, 0), 0, "wait as-drop reader ready");
    if word != 1 { fail("as-drop reader ready bit"); }
    delete_cap(pair.0, "drop init AS cap while active reader uses it");
    let marker = 0x51a7_7e57u64;
    expect_eq(syscall(SYS_FRAME_WRITE, f, &marker as *const u64 as usize, 8, 0), 0, "frame stays pinned after init AS handle drop");
    expect_eq(syscall(SYS_TASK_KILL, pair.1, 0, 0, 0), 0, "kill reader owning last AS handle");
    if wait_status(pair.1) != status_killed() {
        fail("active AS was destroyed before its last task reference dropped");
    }
    delete_cap(pair.1, "delete as-drop TCB");
    delete_cap(gate, "delete tlb as-drop gate");
    // The destroyed AS released its PTE references; the frame cap alone now
    // pins the frame and can be mapped into a brand-new address space.
    let fresh_as = as_create();
    map_page(fresh_as, f, VA_DATA2, PROT_READ, "remap frame after old AS destruction");
    expect_eq(syscall(SYS_UNMAP, fresh_as, VA_DATA2, 0, 0), 0, "unmap frame after old AS destruction");
    delete_cap(fresh_as, "delete remap AS");
    delete_cap(f, "delete as-drop frame");

    // Case 5: revoking a delegated frame capability from a running reader
    // removes the cap but cannot invalidate an already-established PTE or
    // release the frame while that PTE and init's root cap hold references.
    let f = frame_alloc();
    let pair = load_task(TLB_TOUCHER_IMG, 1);
    map_page(pair.0, f, VA_TOUCH, PROT_READ | PROT_WRITE, "map revoke reader");
    let gate = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "tlb revoke gate");
    expect_eq(syscall(SYS_CAP_GRANT, pair.1, 0, gate, RIGHT_NOTIFY), 0, "grant revoke gate");
    expect_eq(syscall(SYS_CAP_GRANT, pair.1, 1, f, RIGHT_READ), 1, "grant delegated frame cap to active reader");
    start_task(pair.1, "start revoke reader");
    expect_eq(syscall(SYS_NOTIFY_WAIT, gate, &mut word as *mut u64 as usize, 1, 0), 0, "wait revoke reader ready");
    if word != 1 { fail("revoke reader ready bit"); }
    expect_eq(syscall(SYS_REVOKE, f, 0, 0, 0), 0, "revoke delegated frame cap while reader active");
    expect_eq(syscall(SYS_FRAME_WRITE, f, &marker as *const u64 as usize, 8, 0), 0, "frame remains live after delegated cap revoke");
    expect_eq(syscall(SYS_TASK_KILL, pair.1, 0, 0, 0), 0, "kill reader after delegated cap revoke");
    if wait_status(pair.1) != status_killed() {
        fail("delegated-cap revoke disturbed an established live mapping");
    }
    cleanup_task(pair.1, pair.0);
    delete_cap(gate, "delete tlb revoke gate");
    delete_cap(f, "delete revoked-delegate frame");
    done("targeted stale-TLB downgrade, unmap, shared-alias and active AS/cap lifetime fault");
}

fn test_shared_frame_independent_spaces() {
    let f = frame_alloc();
    let observer = load_task(FRAME_SHARER_IMG, 1);
    let writer = load_task(FRAME_SHARER_IMG, 0);
    for (pair, what) in [(observer, "observer"), (writer, "writer")] {
        expect_eq(syscall(SYS_CAP_GRANT, pair.1, 1, pair.0, RIGHT_MAP), 1, what);
        expect_eq(syscall(SYS_CAP_GRANT, pair.1, 2, f, RIGHT_READ | RIGHT_WRITE), 2, what);
    }
    let og = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "observer gate");
    let wg = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "writer gate");
    expect_eq(syscall(SYS_CAP_GRANT, observer.1, 3, og, RIGHT_NOTIFY), 3, "observer gate grant");
    expect_eq(syscall(SYS_CAP_GRANT, writer.1, 3, wg, RIGHT_NOTIFY), 3, "writer gate grant");
    // Observer is scheduled first and waits for MAGIC1. Writer then starts in
    // a different address space and publishes MAGIC1 through the shared PTE.
    start_task(observer.1, "start independent-AS observer");
    let mut word = 0u64;
    expect_eq(syscall(SYS_NOTIFY_WAIT, og, &mut word as *mut u64 as usize, 1, 0), 0, "observer ready");
    if word != 1 { fail("independent-AS observer ready bit"); }
    start_task(writer.1, "start independent-AS writer");
    expect_eq(syscall(SYS_NOTIFY_WAIT, wg, &mut word as *mut u64 as usize, 1, 0), 0, "writer ready");
    if word != 1 { fail("independent-AS writer ready bit"); }
    // MAGIC2 acknowledged here is produced by the writer only after it reads
    // the observer's store through its own independent page table.
    expect_eq(syscall(SYS_NOTIFY_WAIT, wg, &mut word as *mut u64 as usize, 2, 0), 0, "writer observed observer store");
    if word != 2 { fail("independent-AS writer acknowledgement bit"); }
    expect_eq(syscall(SYS_NOTIFY_WAIT, og, &mut word as *mut u64 as usize, 2, 0), 0, "observer store completed");
    if word != 2 { fail("independent-AS observer acknowledgement bit"); }
    if wait_status(observer.1) != 0 { fail("independent-AS observer did not exit cleanly"); }
    expect_eq(syscall(SYS_TASK_KILL, writer.1, 0, 0, 0), 0, "stop independent-AS writer");
    if wait_status(writer.1) >> STATUS_KIND_SHIFT != STATUS_KILLED { fail("independent-AS writer was not killed"); }
    cleanup_task(observer.1, observer.0);
    cleanup_task(writer.1, writer.0);
    delete_cap(og, "delete observer gate");
    delete_cap(wg, "delete writer gate");
    delete_cap(f, "delete independent-AS shared frame");
    done("independent address spaces share one frame with cross-hart stores observed by both tasks");
}

fn test_task_wait_cycle_rejected() {
    let a = load_task(WAIT_CYCLER_IMG, 0);
    let b = load_task(WAIT_CYCLER_IMG, 1);
    // A may wait for B, and B may wait for A, using explicit TCB grants.
    expect_eq(syscall(SYS_CAP_GRANT, a.1, 0, b.1, RIGHT_TCTL), 0, "grant B tcb to A");
    expect_eq(syscall(SYS_CAP_GRANT, b.1, 0, a.1, RIGHT_TCTL), 0, "grant A tcb to B");
    start_task(a.1, "start first wait-cycle participant");
    start_task(b.1, "start second wait-cycle participant");
    // Whichever becomes the second waiter gets ERR_BUSY and exits 77; the
    // first waiter is woken with that exit status and exits 77 as well. If
    // cycle rejection is broken both block forever and QEMU reports deadlock.
    if wait_status(a.1) != 77 || wait_status(b.1) != 77 {
        fail("task wait cycle was not rejected and unwound via normal exit");
    }
    cleanup_task(a.1, a.0);
    cleanup_task(b.1, b.0);
    done("task wait cycle rejected with ERR_BUSY and first waiter wakes with normal exit status");
}

fn test_frame_donation_and_reuse() {
    let f = must(syscall(SYS_FRAME_ALLOC, AUTH, 0, 0, 0), "frame alloc for donation");
    let marker = 0x1122_3344_5566_7788u64;
    expect_eq(syscall(SYS_FRAME_WRITE, f, &marker as *const u64 as usize, 8, 0), 0, "write before donation");
    // A derived cap still aliases the frame: transferring only the original
    // handle must fail without consuming it.
    let alias = must(syscall(SYS_DERIVE, f, RIGHT_DONATE, 0, 0), "derive donate alias");
    expect_eq(syscall(SYS_FRAME_DONATE, f, 0, 0, 0), ERR_BUSY, "reject donation while alias exists");
    expect_eq(syscall(SYS_FRAME_WRITE, f, &marker as *const u64 as usize, 8, 0), 0, "failed donation preserves handle");
    delete_cap(alias, "delete donate alias");
    // A live PTE also owns a reference. Donation must fail while an AS maps
    // the frame, even though only one capability handle now names it.
    let as_h = must(syscall(SYS_AS_CREATE, AUTH, 0, 0, 0), "create AS for donation guard");
    expect_eq(syscall(SYS_MAP, as_h, f, VA_DATA3, PROT_READ), 0, "map frame before donation guard");
    expect_eq(syscall(SYS_FRAME_DONATE, f, 0, 0, 0), ERR_BUSY, "reject donation while PTE pins frame");
    expect_eq(syscall(SYS_FRAME_WRITE, f, &marker as *const u64 as usize, 8, 0), 0, "mapped frame remains owned after failed donate");
    expect_eq(syscall(SYS_UNMAP, as_h, VA_DATA3, 0, 0), 0, "unmap before donation");
    delete_cap(as_h, "delete empty AS after unmap");
    expect_eq(syscall(SYS_FRAME_DONATE, f, 0, 0, 0), 0, "donate sole frame handle");
    expect_eq(syscall(SYS_FRAME_WRITE, f, &marker as *const u64 as usize, 8, 0), ERR_BADF, "donated handle must be invalid");
    // Its slot is already empty; deleting again would be BADF by contract.
    // Repeated alloc/donate illustrates that the new owner can itself return
    // resources to the kernel bank without any kernel direct allocation call.
    for _ in 0..32 {
        let fresh = must(syscall(SYS_FRAME_ALLOC, AUTH, 0, 0, 0), "alloc from donated bank");
        let value = 0xaabb_ccdd_eeff_0011u64;
        expect_eq(syscall(SYS_FRAME_WRITE, fresh, &value as *const u64 as usize, 8, 0), 0, "new owner writes donated frame");
        expect_eq(syscall(SYS_FRAME_DONATE, fresh, 0, 0, 0), 0, "re-donate frame");
        // Re-donation already cleared the slot; the next alloc reuses it.
    }
    done("user frame donation rejects alias and live-PTE pins, transfers sole ownership and feeds reusable bank");
}

fn test_mmio_capability_and_user_uart() {
    expect_eq(
        syscall(SYS_MMIO_CREATE, AUTH, 0x1000_0001, 1, 0),
        ERR_INVAL,
        "reject unaligned MMIO base",
    );
    expect_eq(
        syscall(SYS_MMIO_CREATE, AUTH, 0x8000_0000, 1, 0),
        ERR_INVAL,
        "reject RAM as MMIO",
    );
    let mmio = must(
        syscall(SYS_MMIO_CREATE, AUTH, 0x1000_0000, 1, 0),
        "create UART MMIO capability",
    );
    let ro = must(
        syscall(SYS_DERIVE, mmio, PROT_READ, 0, 0),
        "derive read-only UART capability",
    );
    let ro_as = as_create();
    expect_eq(
        syscall(SYS_MMIO_MAP, ro_as, ro, 0x3000_0000, PROT_READ | PROT_WRITE),
        ERR_PERM,
        "read-only MMIO cap cannot map writable",
    );
    expect_eq(
        syscall(SYS_MMIO_MAP, ro_as, ro, 0x3000_0000, PROT_READ),
        0,
        "map read-only UART page",
    );
    expect_eq(
        syscall(SYS_MMIO_MAP, ro_as, mmio, 0x3000_0000, PROT_READ),
        ERR_INVAL,
        "reject occupied UART virtual page",
    );
    delete_cap(ro, "delete read-only MMIO cap");
    delete_cap(ro_as, "delete read-only MMIO address space");

    let as_h = as_create();
    expect_eq(
        syscall(SYS_MMIO_MAP, as_h, mmio, 0x3000_0000, PROT_READ | PROT_WRITE),
        0,
        "map UART into driver address space",
    );
    let tcb = load_into(as_h, UART_DRIVER_IMG, 0);
    start_task(tcb, "start U-mode UART driver");
    if wait_status(tcb) != 0 {
        fail("U-mode UART driver faulted or was killed");
    }
    cleanup_task(tcb, as_h);
    delete_cap(mmio, "delete UART MMIO cap");
    done("protected MMIO rights, collision rollback and real U-mode UART transmit");
}

fn test_interrupt_driven_user_uart() {
    let mut irq = must(syscall(SYS_IRQ_CREATE, AUTH, 10, 0, 0), "create UART irq 10");
    let as_h = as_create();
    let mmio = must(
        syscall(SYS_MMIO_CREATE, AUTH, 0x1000_0000, 1, 0),
        "create interrupt-driver UART MMIO",
    );
    expect_eq(
        syscall(SYS_MMIO_MAP, as_h, mmio, 0x3000_0000, PROT_READ | PROT_WRITE),
        0,
        "map UART for interrupt-driven driver",
    );
    let tcb = load_into(as_h, UART_IRQ_DRIVER_IMG, 0);
    expect_eq(
        syscall(SYS_CAP_GRANT, tcb, 0, irq, RIGHT_WAIT),
        0,
        "grant irq notification at driver slot 0",
    );
    start_task(tcb, "start interrupt-driven UART driver");
    if wait_status(tcb) != 0 {
        fail("interrupt-driven UART driver did not exit cleanly");
    }
    cleanup_task(tcb, as_h);
    delete_cap(mmio, "delete interrupt-driver MMIO");
    delete_cap(irq, "delete first UART irq binding");

    // A driver killed while blocked waiting for its interrupt must release
    // its wait and capability references. Only after those drops may init
    // unbind the last notification reference and reuse the same PLIC source.
    irq = must(syscall(SYS_IRQ_CREATE, AUTH, 10, 0, 0), "rebind UART irq after cleanup");
    let dead_as = as_create();
    let dead_tcb = load_into(dead_as, UART_IRQ_DRIVER_IMG, 2);
    expect_eq(
        syscall(SYS_CAP_GRANT, dead_tcb, 0, irq, RIGHT_WAIT),
        0,
        "grant irq notification to doomed driver",
    );
    start_task(dead_tcb, "start blocked doomed driver");
    yield_times(3);
    expect_eq(syscall(SYS_TASK_KILL, dead_tcb, 0, 0, 0), 0, "kill blocked UART driver");
    if wait_status(dead_tcb) != status_killed() {
        fail("doomed UART driver was not reported killed");
    }
    cleanup_task(dead_tcb, dead_as);
    delete_cap(irq, "unbind UART irq after driver death");

    irq = must(syscall(SYS_IRQ_CREATE, AUTH, 10, 0, 0), "create restarted UART irq");
    let restart_as = as_create();
    let restart_mmio = must(
        syscall(SYS_MMIO_CREATE, AUTH, 0x1000_0000, 1, 0),
        "create restarted UART MMIO",
    );
    expect_eq(
        syscall(SYS_MMIO_MAP, restart_as, restart_mmio, 0x3000_0000, PROT_READ | PROT_WRITE),
        0,
        "map UART into restarted driver",
    );
    let restart = load_into(restart_as, UART_IRQ_DRIVER_IMG, 1);
    expect_eq(
        syscall(SYS_CAP_GRANT, restart, 0, irq, RIGHT_WAIT),
        0,
        "grant fresh irq notification to restarted driver",
    );
    start_task(restart, "start restarted interrupt-driven UART driver");
    if wait_status(restart) != 0 {
        fail("restarted interrupt-driven UART driver did not exit cleanly");
    }
    cleanup_task(restart, restart_as);
    delete_cap(restart_mmio, "delete restarted UART MMIO");
    delete_cap(irq, "delete restarted UART irq binding");
    done("PLIC UART interrupt drives user output, blocked-driver death unbinds, restart reuses source");
}

fn test_sdk_kv_service_and_recovery() {
    log("init: sdk service chain\n");
    // Normal path: a real U-mode resource service and a separate ordinary
    // client communicate only through typed SDK RPC and transferred handles.
    // A third service is called synchronously by KV before each request is
    // applied, so the resource server itself depends on service-to-service RPC.
    let audit_ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "audit endpoint");
    let (audit_as, audit_svc) = load_task(AUDIT_SERVICE_IMG, 0);
    expect_eq(
        syscall(SYS_CAP_GRANT, audit_svc, 0, audit_ep, RIGHT_RECV),
        0,
        "grant audit service receive",
    );
    let ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "kv endpoint");
    let (svc_as, svc) = load_task(KV_SERVICE_IMG, 0);
    expect_eq(
        syscall(SYS_CAP_GRANT, svc, 0, ep, RIGHT_RECV),
        0,
        "grant kv service receive",
    );
    expect_eq(
        syscall(SYS_CAP_GRANT, svc, 2, audit_ep, RIGHT_SEND),
        2,
        "grant kv service audit client",
    );
    let client_send = must(syscall(SYS_DERIVE, ep, RIGHT_SEND, 0, 0), "derive kv client");
    let (client_as, client) = load_task(KV_CLIENT_IMG, 0);
    expect_eq(
        syscall(SYS_CAP_GRANT, client, 0, client_send, RIGHT_SEND),
        0,
        "grant kv client send",
    );
    expect_eq(
        syscall(SYS_CAP_GRANT, client, 3, audit_ep, RIGHT_SEND),
        3,
        "grant kv client audit client",
    );
    start_task(audit_svc, "audit service start");
    start_task(svc, "kv service start");
    start_task(client, "kv client start");
    if wait_status(client) != 0 { fail("kv SDK client normal workflow"); }
    if wait_status(svc) != 0 { fail("kv service normal shutdown"); }
    if wait_status(audit_svc) != 0 { fail("audit service normal shutdown"); }
    cleanup_task(audit_svc, audit_as);
    cleanup_task(client, client_as);
    cleanup_task(svc, svc_as);
    delete_cap(client_send, "delete derived kv client send");
    delete_cap(ep, "delete normal kv endpoint");
    delete_cap(audit_ep, "delete normal audit endpoint");

    // Failure/recovery path: old server removes an in-flight call then stalls
    // without replying. Killing it must fail that call deterministically.
    let audit_ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "recovery audit endpoint");
    let (audit_as, audit_svc) = load_task(AUDIT_SERVICE_IMG, 0);
    expect_eq(
        syscall(SYS_CAP_GRANT, audit_svc, 0, audit_ep, RIGHT_RECV),
        0,
        "grant recovery audit receive",
    );
    let old_ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "old kv endpoint");
    let note = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "kv recovery notify");
    let (old_as, old_svc) = load_task(KV_SERVICE_IMG, 1);
    expect_eq(
        syscall(SYS_CAP_GRANT, old_svc, 0, old_ep, RIGHT_RECV),
        0,
        "grant old svc receive",
    );
    expect_eq(
        syscall(SYS_CAP_GRANT, old_svc, 2, audit_ep, RIGHT_SEND),
        2,
        "grant old svc audit client",
    );
    expect_eq(
        syscall(SYS_CAP_GRANT, old_svc, 1, note, RIGHT_NOTIFY | RIGHT_WAIT),
        1,
        "grant old svc control notify",
    );
    let control_ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "recovery control endpoint");
    let control_recv = must(
        syscall(SYS_DERIVE, control_ep, RIGHT_RECV, 0, 0),
        "derive recovery control receive",
    );
    let (rec_as, rec_client) = load_task(KV_CLIENT_IMG, 1);
    expect_eq(
        syscall(SYS_CAP_GRANT, rec_client, 0, old_ep, RIGHT_SEND),
        0,
        "grant recovery client old service",
    );
    expect_eq(
        syscall(SYS_CAP_GRANT, rec_client, 3, audit_ep, RIGHT_SEND),
        3,
        "grant recovery client audit client",
    );
    expect_eq(
        syscall(SYS_CAP_GRANT, rec_client, 1, control_recv, RIGHT_RECV),
        1,
        "grant recovery control receive",
    );
    start_task(audit_svc, "recovery audit service start");
    start_task(old_svc, "old kv service start");
    start_task(rec_client, "recovering kv client start");
    let mut word = 0u64;
    expect_eq(
        syscall(SYS_NOTIFY_WAIT, note, &mut word as *mut u64 as usize, 1, 0),
        0,
        "wait for old service to accept call",
    );
    if word & 1 == 0 { fail("old kv service acceptance signal"); }
    expect_eq(syscall(SYS_TASK_KILL, old_svc, 0, 0, 0), 0, "kill old kv service");
    if wait_status(old_svc) != status_killed() { fail("old kv service killed status"); }
    cleanup_task(old_svc, old_as);

    // Only after the old instance is gone is a replacement endpoint created.
    // Its capability is delivered to the existing client through its control
    // endpoint; no register-level request marshalling occurs in the client.
    let new_ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "new kv endpoint");
    let (new_as, new_svc) = load_task(KV_SERVICE_IMG, 0);
    expect_eq(
        syscall(SYS_CAP_GRANT, new_svc, 0, new_ep, RIGHT_RECV),
        0,
        "grant replacement svc receive",
    );
    expect_eq(
        syscall(SYS_CAP_GRANT, new_svc, 2, audit_ep, RIGHT_SEND),
        2,
        "grant replacement svc audit client",
    );
    start_task(new_svc, "replacement kv service start");
    // CAP_SEND moves only a leaf capability. Derive a least-privilege send
    // handle from the original endpoint, and another for the control channel;
    // the originals stay with init because they now have child capabilities.
    let new_send = must(
        syscall(SYS_DERIVE, new_ep, RIGHT_SEND, 0, 0),
        "derive replacement endpoint send handle",
    );
    let control_send = must(
        syscall(SYS_DERIVE, control_ep, RIGHT_SEND, 0, 0),
        "derive control channel send handle",
    );
    let envelope = [0x4b56_5245_434f_5632u64, 1, 0, 0];
    let moved = [new_send as u64];
    expect_eq(
        syscall(
            SYS_CAP_SEND_TAGGED,
            control_send,
            envelope.as_ptr() as usize,
            moved.as_ptr() as usize,
            1,
        ),
        0,
        "deliver replacement endpoint capability",
    );
    if wait_status(rec_client) != 0 { fail("existing client did not recover on replacement"); }
    if wait_status(new_svc) != 0 { fail("replacement kv service shutdown"); }
    if wait_status(audit_svc) != 0 { fail("recovery audit service shutdown"); }
    cleanup_task(audit_svc, audit_as);
    cleanup_task(rec_client, rec_as);
    cleanup_task(new_svc, new_as);
    delete_cap(control_recv, "delete recovery control receive");
    delete_cap(control_ep, "delete recovery control endpoint");
    delete_cap(new_ep, "delete replacement kv endpoint");
    delete_cap(old_ep, "delete old kv endpoint");
    delete_cap(note, "delete recovery notify");
    delete_cap(audit_ep, "delete recovery audit endpoint");
    done("U-mode KV service, typed SDK client, in-flight death and capability recovery");
}

#[cfg(aista_random_suite)]
fn test_capability_slot_churn() {
    let mut tasks = [(0usize, 0usize); 2];
    for slot in 0..2 {
        tasks[slot] = load_task(CAP_CHURN_IMG, 1024);
        // The worker receives only authority needed to allocate its own IPC
        // objects; it never receives the loader's full authority.
        expect_eq(
            syscall(SYS_CAP_GRANT, tasks[slot].1, 0, AUTH, RIGHT_ALLOC_IPC),
            0,
            "grant churn worker limited allocation authority",
        );
        start_task(tasks[slot].1, "start capability slot churn");
    }
    for slot in 0..2 {
        if wait_status(tasks[slot].1) != 0 { fail("capability slot churn exposed stale handle or wrong error"); }
        cleanup_task(tasks[slot].1, tasks[slot].0);
    }
    done("opt-in two tasks churned 1024 create/delete/reuse cycles each rejecting stale tagged and legacy handles");
}

#[cfg(aista_random_suite)]
fn test_randomized_syscall_storm() {
    let mut tasks = [(0usize, 0usize); 4];
    for slot in 0..4 {
        tasks[slot] = load_task(CHAOS_IMG, 0x1357 + slot * 0x1021);
        start_task(tasks[slot].1, "start deterministic syscall storm");
    }
    for slot in 0..4 {
        if wait_status(tasks[slot].1) != 0 { fail("randomized syscall storm observed a bad reply/panic"); }
        cleanup_task(tasks[slot].1, tasks[slot].0);
    }
    done("opt-in deterministic pseudo-random syscall storm completed without blocking or panic");
}

#[cfg(aista_random_suite)]
fn test_smp_legal_mutation_fuzz() {
    let before = get_accounting_info();
    let team_ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "fuzz team ep");
    let team_notif = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "fuzz team notif");
    let mut workers = [(0usize, 0usize); 4];
    for i in 0..4 {
        let ut = must(syscall(SYS_UNTYPED_CREATE, AUTH, 8, 0, 0), "fuzz worker untyped");
        let (as_h, tcb) = load_task(FUZZ_WORKER_IMG, 0x9001 + i * 7919);
        expect_eq(syscall(SYS_CAP_GRANT, tcb, 0, ut, RIGHT_RETYPE), 0, "grant fuzz untyped");
        expect_eq(
            syscall(SYS_CAP_GRANT, tcb, 1, as_h, RIGHT_MAP | RIGHT_UNMAP | RIGHT_PROTECT),
            1,
            "grant fuzz AS",
        );
        expect_eq(
            syscall(SYS_CAP_GRANT, tcb, 2, team_ep, RIGHT_SEND | RIGHT_RECV),
            2,
            "grant fuzz team ep",
        );
        expect_eq(
            syscall(SYS_CAP_GRANT, tcb, 3, team_notif, RIGHT_NOTIFY | RIGHT_WAIT),
            3,
            "grant fuzz team notif",
        );
        delete_cap(ut, "drop init ref on fuzz worker untyped");
        workers[i] = (as_h, tcb);
    }
    for i in 0..4 {
        start_task(workers[i].1, "start SMP legal-mutation fuzz worker");
    }
    for i in 0..4 {
        if wait_status(workers[i].1) != 0 {
            fail("SMP legal-mutation fuzz worker observed invariant violation");
        }
        cleanup_task(workers[i].1, workers[i].0);
    }
    delete_cap(team_notif, "delete fuzz team notif");
    delete_cap(team_ep, "delete fuzz team ep");
    let after = get_accounting_info();
    assert_accounting_eq(&before, &after, "SMP legal-mutation fuzz leaked kernel resources");
    done("opt-in 4-hart concurrent legal-mutation SMP fuzz completed with zero resource leaks");
}

#[cfg(aista_migrate_suite)]
fn test_forced_migration_and_stale_tlb() {
    let before = get_accounting_info();
    // 1. Live forced migration via IPI: start pinned on hart 1, migrate to hart 2.
    let gate = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "forced-mig gate");
    let (p_as, p_tcb) = load_task(AFFINITY_PROBE_IMG, 1 | ((1usize << 2) << 8));
    expect_eq(syscall(SYS_CAP_GRANT, p_tcb, 0, gate, RIGHT_NOTIFY), 0, "grant mig gate");
    expect_eq(syscall(SYS_TASK_AFFINITY, p_tcb, 1 << 1, 0, 0), 0, "pin probe hart 1");
    start_task(p_tcb, "start live migration probe");
    let mut word = 0u64;
    expect_eq(syscall(SYS_NOTIFY_WAIT_MASK, gate, &mut word as *mut u64 as usize, 1, 0), 0, "wait probe on hart 1");
    // Force immediate live migration to hart 2 via IPI!
    expect_eq(syscall(SYS_TASK_AFFINITY, p_tcb, 1 << 2, 0, 0), 0, "force migrate probe to hart 2");
    expect_eq(syscall(SYS_NOTIFY_WAIT_MASK, gate, &mut word as *mut u64 as usize, 2, 0), 0, "wait probe arrived on hart 2");
    if wait_status(p_tcb) != 0 {
        fail("forced live migration probe failed");
    }
    cleanup_task(p_tcb, p_as);
    delete_cap(gate, "delete forced-mig gate");

    // 2. Forced migration across harts 1 -> 2 -> 3 concurrent with PROTECT downgrade
    //    and UNMAP + reclaim: verifies synchronous TLB shootdown across all
    //    previously-visited harts with zero stale writable/readable entries.
    const VA_TOUCH: usize = 0x5000_0000;
    for mode in 0..2usize {
        let f = frame_alloc();
        let pair = load_task(TLB_TOUCHER_IMG, mode);
        map_page(pair.0, f, VA_TOUCH, PROT_READ | PROT_WRITE, "map forced-mig toucher");
        let tg = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "forced-mig tlb gate");
        expect_eq(syscall(SYS_CAP_GRANT, pair.1, 0, tg, RIGHT_NOTIFY), 0, "grant forced-mig tlb gate");
        expect_eq(syscall(SYS_TASK_AFFINITY, pair.1, 1 << 1, 0, 0), 0, "pin toucher hart 1");
        start_task(pair.1, "start forced-mig toucher");
        expect_eq(syscall(SYS_NOTIFY_WAIT, tg, &mut word as *mut u64 as usize, 1, 0), 0, "toucher warm hart 1");
        expect_eq(syscall(SYS_TASK_AFFINITY, pair.1, 1 << 2, 0, 0), 0, "migrate toucher hart 2");
        yield_times(4);
        expect_eq(syscall(SYS_TASK_AFFINITY, pair.1, 1 << 3, 0, 0), 0, "migrate toucher hart 3");
        yield_times(4);
        if mode == 0 {
            expect_eq(syscall(SYS_PROTECT, pair.0, VA_TOUCH, PROT_READ, 0), 0, "protect during forced migration");
        } else {
            expect_eq(syscall(SYS_UNMAP, pair.0, VA_TOUCH, 0, 0), 0, "unmap during forced migration");
        }
        let st = wait_status(pair.1);
        let expected_cause = if mode == 0 { 15 } else { 13 };
        if status_kind(st) != STATUS_FAULTED || (st & 0xffff_ffff) != expected_cause {
            fail("forced-migration stale-TLB fault mismatch");
        }
        cleanup_task(pair.1, pair.0);
        delete_cap(tg, "delete forced-mig tlb gate");
        delete_cap(f, "delete forced-mig tlb frame");
    }
    let after = get_accounting_info();
    assert_accounting_eq(&before, &after, "forced migration test leaked resources");
    done("opt-in forced IPI migration across harts 1->2->3 concurrent with PROTECT/UNMAP shootdown");
}

#[cfg(aista_migrate_suite)]
fn test_cooperative_task_migration() {
    let mut tasks = [(0usize, 0usize); 4];
    for slot in 0..4 {
        tasks[slot] = load_task(MIGRATOR_IMG, 20_000);
        start_task(tasks[slot].1, "start migration probe");
    }
    let mut observed = 0u64;
    let mut moved = 0u32;
    for slot in 0..4 {
        let mask = wait_status(tasks[slot].1);
        if mask.count_ones() > 1 { moved += 1; }
        observed |= mask;
        cleanup_task(tasks[slot].1, tasks[slot].0);
    }
    if observed.count_ones() < 4 || moved < 2 {
        fail("migration probes did not observe enough work moving between physical harts");
    }
    done("opt-in cooperative tasks observed running on all four physical harts");
}

#[cfg(aista_fault_suite)]
fn test_injected_reply_receive_retry() {
    let before = get_accounting_info();
    // Site 1: SYS_RECV_REPLY copy-to-user fault preserves queued call and retries once.
    let ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "fault suite endpoint");
    let server = load_task(REPLIER_IMG, 4);
    expect_eq(syscall(SYS_CAP_GRANT, server.1, 0, ep, RIGHT_RECV), 0, "grant fault-suite replier");
    start_task(server.1, "start fault-injected replier");
    let mut request = [0x1234u64, 0x5566, 0x7788, 0];
    let mut answer = [0u64; 4];
    expect_eq(syscall(SYS_CALL, ep, request.as_mut_ptr() as usize, answer.as_mut_ptr() as usize, 0), 0, "call after injected receive fault");
    if answer[0] != 0x1235 || answer[1] != 0x5245_504c_594f_4b31 || answer[2] != (0x7788 ^ 0x55aa_55aa_1234_5678) {
        fail("fault-injected receive retry returned wrong reply");
    }
    if wait_status(server.1) != 0 { fail("fault-suite replier status"); }
    cleanup_task(server.1, server.0);
    delete_cap(ep, "delete fault-suite endpoint");
    done("opt-in RECV_REPLY copy fault returns ERR_FAULT, retains queued call and retries once");

    // Site 2: SYS_RECV_CAPS copy-to-user fault retains queued message and cap intact.
    let ep2 = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "fault site 2 ep");
    let n2 = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "fault site 2 notif");
    let payload = [0xfa11_0002u64, 2, 3, 4];
    let send_h = [n2 as u64];
    expect_eq(syscall(SYS_CAP_SEND_TAGGED, ep2, payload.as_ptr() as usize, send_h.as_ptr() as usize, 1), 0, "queue cap for site 2");
    let mut got = [0u64; 4];
    let dst = [40u16];
    expect_eq(syscall(SYS_TEST_FAULT, 2, 0, 0, 0), 0, "arm site 2");
    expect_eq(syscall(SYS_RECV_CAPS, ep2, got.as_mut_ptr() as usize, dst.as_ptr() as usize, 1), ERR_FAULT, "site 2 recv_caps fault");
    expect_eq(syscall(SYS_CAP_RESOLVE, 40, 0, 0, 0), ERR_BADF, "site 2 destination slot stays empty");
    expect_eq(syscall(SYS_RECV_CAPS, ep2, got.as_mut_ptr() as usize, dst.as_ptr() as usize, 1), 1, "site 2 retry recv_caps");
    if got != payload { fail("site 2 payload mismatch"); }
    let recv_n = must(syscall(SYS_CAP_RESOLVE, 40, 0, 0, 0), "site 2 resolve cap");
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, recv_n, 1, 0, 0), 0, "site 2 transferred notif works");
    delete_cap(recv_n, "delete site 2 notif");
    delete_cap(ep2, "delete site 2 ep");

    // Site 3: SYS_REPLY copy-from-user fault preserves Reply cap for retry.
    let ep3 = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "fault site 3 ep");
    let s3 = load_task(REPLIER_IMG, 5);
    expect_eq(syscall(SYS_CAP_GRANT, s3.1, 0, ep3, RIGHT_RECV), 0, "grant site 3 replier");
    start_task(s3.1, "start site 3 replier");
    answer = [0u64; 4];
    expect_eq(syscall(SYS_CALL, ep3, request.as_mut_ptr() as usize, answer.as_mut_ptr() as usize, 0), 0, "site 3 call survives reply fault");
    if answer[0] != 0x1235 || answer[1] != 0x5245_504c_594f_4b31 { fail("site 3 answer mismatch"); }
    if wait_status(s3.1) != 0 { fail("site 3 replier failed"); }
    cleanup_task(s3.1, s3.0);
    delete_cap(ep3, "delete site 3 ep");

    // Site 4: SYS_NOTIFY_WAIT_MASK copy-to-user fault preserves pending bits.
    let n4 = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "fault site 4 notif");
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, n4, 0xaa, 0, 0), 0, "site 4 signal");
    let mut w = 0u64;
    expect_eq(syscall(SYS_TEST_FAULT, 4, 0, 0, 0), 0, "arm site 4");
    expect_eq(syscall(SYS_NOTIFY_WAIT_MASK, n4, &mut w as *mut u64 as usize, 0xff, 1), ERR_FAULT, "site 4 wait fault");
    expect_eq(syscall(SYS_NOTIFY_WAIT_MASK, n4, &mut w as *mut u64 as usize, 0xff, 1), 0, "site 4 wait retry");
    if w != 0xaa { fail("site 4 lost pending bits"); }
    delete_cap(n4, "delete site 4 notif");

    // Site 5: SYS_MAP intermediate L0 page-table OOM rolls back L1 PTE & PT page cleanly.
    let as5 = as_create();
    let f5 = frame_alloc();
    let before_map = get_accounting_info();
    const FAULT_HIGH_VA: usize = 0x2_0000_0000;
    expect_eq(syscall(SYS_TEST_FAULT, 5, 0, 0, 0), 0, "arm site 5");
    expect_eq(syscall(SYS_MAP, as5, f5, FAULT_HIGH_VA, PROT_READ | PROT_WRITE), ERR_NOMEM, "site 5 map PT OOM");
    let after_oom = get_accounting_info();
    if after_oom.pt_pages_used != before_map.pt_pages_used {
        fail("site 5 leaked L1 page-table page on OOM rollback");
    }
    expect_eq(syscall(SYS_MAP, as5, f5, FAULT_HIGH_VA, PROT_READ | PROT_WRITE), 0, "site 5 map retry");
    expect_eq(syscall(SYS_UNMAP, as5, FAULT_HIGH_VA, 0, 0), 0, "site 5 unmap");
    delete_cap(f5, "delete site 5 frame");
    delete_cap(as5, "delete site 5 AS");

    // Site 6: SYS_CALL copy-from-user fault leaks zero Reply objects.
    let ep6 = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "fault site 6 ep");
    let before_call = get_accounting_info();
    expect_eq(syscall(SYS_TEST_FAULT, 6, 0, 0, 0), 0, "arm site 6");
    expect_eq(syscall(SYS_CALL, ep6, request.as_mut_ptr() as usize, answer.as_mut_ptr() as usize, 0), ERR_FAULT, "site 6 call fault");
    let after_call = get_accounting_info();
    if after_call.replies_used != before_call.replies_used {
        fail("site 6 leaked Reply object on copy-from-user fault");
    }
    delete_cap(ep6, "delete site 6 ep");

    let after = get_accounting_info();
    assert_accounting_eq(&before, &after, "multi-site fault injection leaked kernel resources");
    done("opt-in 6-site deterministic fault injection matrix rollback and zero-leak verified");
}

fn test_user_elf64_loader() {
    let before = get_accounting_info();
    // Reject truncated/malformed ELF header cleanly in U-mode without leaking AS.
    let bad_as = as_create();
    let bad_img = [0u8; 32];
    if elf_loader::load_elf64_into(AUTH, bad_as, &bad_img, 0, syscall, syscall5).is_ok() {
        fail("ELF loader accepted invalid header");
    }
    delete_cap(bad_as, "delete bad ELF AS");

    // Load genuine multi-segment W^X RISC-V ELF64 executable (.text/.rodata/.data/.bss).
    let elf_as = as_create();
    let tcb = match elf_loader::load_elf64_into(AUTH, elf_as, ELF_DEMO_ELF, 0x55, syscall, syscall5) {
        Ok(h) => h,
        Err(_) => fail("U-mode ELF64 load failed"),
    };
    start_task(tcb, "start ELF64 loaded task");
    if wait_status(tcb) != 0 {
        fail("ELF64 loaded task exited nonzero");
    }
    cleanup_task(tcb, elf_as);
    let after = get_accounting_info();
    assert_accounting_eq(&before, &after, "ELF64 loader leaked resources");
    done("pure U-mode ELF64 loader with W^X segments, .data and zeroed .bss");
}

fn test_dma_addr_capability_boundary() {
    let before = get_accounting_info();
    let f = frame_alloc();
    let pa = syscall(SYS_FRAME_DMA_ADDR, AUTH, f, 0, 0);
    if pa < 0 || (pa as usize) < 0x8020_0000 || (pa as usize & 0xfff) != 0 {
        fail("SYS_FRAME_DMA_ADDR valid query failed");
    }
    // Derived authority lacking RIGHT_DMA must be rejected with ERR_PERM.
    let no_dma_auth = must(
        syscall(SYS_DERIVE, AUTH, RIGHT_ALLOC_FRAME, 0, 0),
        "derive no-DMA auth",
    );
    expect_eq(
        syscall(SYS_FRAME_DMA_ADDR, no_dma_auth, f, 0, 0),
        ERR_PERM,
        "authority without RIGHT_DMA rejected",
    );
    // Read-only frame capability must be rejected with ERR_PERM.
    let ro_f = must(syscall(SYS_DERIVE, f, PROT_READ, 0, 0), "derive ro frame");
    expect_eq(
        syscall(SYS_FRAME_DMA_ADDR, AUTH, ro_f, 0, 0),
        ERR_PERM,
        "read-only frame DMA query rejected",
    );
    expect_eq(
        syscall(SYS_FRAME_DMA_ADDR, f, f, 0, 0),
        ERR_BADF,
        "non-authority handle DMA query rejected",
    );
    delete_cap(ro_f, "delete ro frame");
    delete_cap(no_dma_auth, "delete no-DMA auth");
    delete_cap(f, "delete DMA test frame");
    let after = get_accounting_info();
    assert_accounting_eq(&before, &after, "DMA cap boundary test leaked resources");
    done("capability-gated DMA address query enforces RIGHT_DMA and RW frame rights");
}

fn test_registry_and_persistent_uart_service() {
    let before = get_accounting_info();
    const REG_MAGIC: u64 = 0x5245_4753_5643_0001;
    const REG_OP_REGISTER: u64 = 1;
    const REG_OP_SHUTDOWN: u64 = 3;
    const SVC_UART_ID: u64 = 0x5541_5254;

    let reg_ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "reg rpc ep");
    let reg_in = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "reg inbox ep");
    let reg_out = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "reg outbox ep");
    let (reg_as, reg_tcb) = load_task(REGISTRY_SERVICE_IMG, 0);
    expect_eq(syscall(SYS_CAP_GRANT, reg_tcb, 0, reg_ep, RIGHT_RECV), 0, "grant reg rpc recv");
    expect_eq(syscall(SYS_CAP_GRANT, reg_tcb, 1, reg_in, RIGHT_RECV), 1, "grant reg inbox recv");
    expect_eq(syscall(SYS_CAP_GRANT, reg_tcb, 2, reg_out, RIGHT_SEND), 2, "grant reg outbox send");
    start_task(reg_tcb, "start registry service");

    // Start persistent U-mode 16550 UART driver service with ONLY MMIO + IRQ10 + RPC recv.
    let uart_ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "uart svc ep");
    let uart_mmio = must(syscall(SYS_MMIO_CREATE, AUTH, 0x1000_0000, 1, 0), "uart svc mmio");
    let uart_irq = must(syscall(SYS_IRQ_CREATE, AUTH, 10, 0, 0), "uart svc irq 10");
    let uart_as = as_create();
    expect_eq(
        syscall(SYS_MMIO_MAP, uart_as, uart_mmio, 0x3000_0000, PROT_READ | PROT_WRITE),
        0,
        "map UART MMIO into persistent uart_service",
    );
    let uart_tcb = load_into(uart_as, UART_SERVICE_IMG, 0);
    expect_eq(syscall(SYS_CAP_GRANT, uart_tcb, 0, uart_ep, RIGHT_RECV), 0, "grant uart svc ep");
    expect_eq(syscall(SYS_CAP_GRANT, uart_tcb, 1, uart_irq, RIGHT_WAIT), 1, "grant uart svc irq");
    start_task(uart_tcb, "start persistent uart_service");

    // Register uart_service's send capability into registry_service.
    let uart_send = must(syscall(SYS_DERIVE, uart_ep, RIGHT_SEND, 0, 0), "derive uart svc send");
    let env = [REG_MAGIC, REG_OP_REGISTER, SVC_UART_ID, 0];
    let moved = [uart_send as u64];
    expect_eq(
        syscall(SYS_CAP_SEND_TAGGED, reg_in, env.as_ptr() as usize, moved.as_ptr() as usize, 1),
        0,
        "queue uart cap for registry",
    );
    let reg_req = [REG_MAGIC, REG_OP_REGISTER, SVC_UART_ID, 0];
    let mut reg_rep = [0u64; 4];
    expect_eq(
        syscall(SYS_CALL, reg_ep, reg_req.as_ptr() as usize, reg_rep.as_mut_ptr() as usize, 0),
        0,
        "register uart_service",
    );
    if reg_rep[0] != REG_MAGIC || reg_rep[1] != 0 {
        fail("registry_service register failed");
    }

    // Launch ordinary client holding ONLY Registry send cap + outbox recv cap.
    let (cli_as, cli_tcb) = load_task(SERVICE_CLIENT_IMG, 0);
    expect_eq(syscall(SYS_CAP_GRANT, cli_tcb, 0, reg_ep, RIGHT_SEND), 0, "grant client reg send");
    expect_eq(syscall(SYS_CAP_GRANT, cli_tcb, 1, reg_out, RIGHT_RECV), 1, "grant client inbox recv");
    start_task(cli_tcb, "start discovery service client");

    if wait_status(cli_tcb) != 0 {
        fail("service_client failed");
    }
    if wait_status(uart_tcb) != 0 {
        fail("persistent uart_service shutdown failed");
    }
    let bye_req = [REG_MAGIC, REG_OP_SHUTDOWN, 0, 0];
    expect_eq(
        syscall(SYS_CALL, reg_ep, bye_req.as_ptr() as usize, reg_rep.as_mut_ptr() as usize, 0),
        0,
        "shutdown registry_service",
    );
    if wait_status(reg_tcb) != 0 {
        fail("registry_service shutdown failed");
    }
    cleanup_task(cli_tcb, cli_as);
    cleanup_task(uart_tcb, uart_as);
    cleanup_task(reg_tcb, reg_as);
    delete_cap(uart_irq, "delete uart svc irq");
    delete_cap(uart_mmio, "delete uart svc mmio");
    delete_cap(uart_ep, "delete uart svc ep");
    delete_cap(reg_out, "delete reg outbox");
    delete_cap(reg_in, "delete reg inbox");
    delete_cap(reg_ep, "delete reg ep");
    let after = get_accounting_info();
    assert_accounting_eq(&before, &after, "registry/uart service stack leaked resources");
    done("Service Registry discovery and persistent U-mode UART driver service RPC");
}

#[cfg(aista_virtio_suite)]
fn test_virtio_blk_dma_driver() {
    let before = get_accounting_info();
    let mmio = must(
        syscall(SYS_MMIO_CREATE, AUTH, 0x1000_1000, 8, 0),
        "create VirtIO-MMIO 8-slot capability",
    );
    let dma_frame = frame_alloc();
    let dma_pa = must(
        syscall(SYS_FRAME_DMA_ADDR, AUTH, dma_frame, 0, 0),
        "query VirtIO DMA frame physical address",
    );
    let drv_as = as_create();
    expect_eq(
        syscall(SYS_MMIO_MAP, drv_as, mmio, 0x3000_0000, PROT_READ | PROT_WRITE),
        0,
        "map VirtIO-MMIO window into driver AS",
    );
    map_page(
        drv_as,
        dma_frame,
        0x3100_0000,
        PROT_READ | PROT_WRITE,
        "map DMA frame into driver AS",
    );
    let drv_tcb = load_into(drv_as, VIRTIO_BLK_DRIVER_IMG, dma_pa);
    let mut irqs = [0usize; 8];
    for k in 0..8usize {
        let irq = must(syscall(SYS_IRQ_CREATE, AUTH, 1 + k, 0, 0), "bind virtio PLIC irq");
        irqs[k] = irq;
        expect_eq(
            syscall(SYS_CAP_GRANT, drv_tcb, 1 + k, irq, RIGHT_WAIT),
            (1 + k) as isize,
            "grant virtio irq to driver",
        );
    }
    start_task(drv_tcb, "start U-mode VirtIO-BLK DMA driver");
    if wait_status(drv_tcb) != 0 {
        fail("U-mode VirtIO-BLK DMA driver failed");
    }
    cleanup_task(drv_tcb, drv_as);
    for k in 0..8usize {
        delete_cap(irqs[k], "delete virtio irq");
    }
    delete_cap(dma_frame, "delete virtio DMA frame");
    delete_cap(mmio, "delete virtio MMIO cap");
    let after = get_accounting_info();
    assert_accounting_eq(&before, &after, "VirtIO-BLK DMA driver test leaked resources");
    done("opt-in U-mode VirtIO-MMIO v2 block driver DMA write/readback and PLIC IRQ");
}

fn test_blob_sdk_zero_copy_shared_frame() {
    // Ordinary client owns the frame and maps it; the service receives a
    // derived Frame capability over the endpoint, maps the same physical page
    // in its own AS, writes an acknowledgement in place and unmaps. Neither
    // task ever receives the other's AS or a raw physical address.
    let ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "blob endpoint");
    let (svc_as, svc) = load_task(BLOB_SERVICE_IMG, 0);
    expect_eq(syscall(SYS_CAP_GRANT, svc, 0, ep, RIGHT_RECV), 0, "grant blob receive");
    expect_eq(
        syscall(SYS_CAP_GRANT, svc, 2, svc_as, RIGHT_MAP | RIGHT_UNMAP | RIGHT_PROTECT),
        2,
        "grant blob service its address-space cap",
    );
    let client_send = must(syscall(SYS_DERIVE, ep, RIGHT_SEND, 0, 0), "derive blob client send");
    let (client_as, client) = load_task(BLOB_CLIENT_IMG, 0);
    expect_eq(
        syscall(SYS_CAP_GRANT, client, 0, client_send, RIGHT_SEND),
        0,
        "grant blob client send",
    );
    expect_eq(
        syscall(SYS_CAP_GRANT, client, 2, AUTH, RIGHT_ALLOC_FRAME),
        2,
        "grant frame-only authority to blob client",
    );
    expect_eq(
        syscall(SYS_CAP_GRANT, client, 3, client_as, RIGHT_MAP | RIGHT_UNMAP | RIGHT_PROTECT),
        3,
        "grant blob client its address-space cap",
    );
    start_task(svc, "blob zero-copy service start");
    start_task(client, "blob zero-copy client start");
    if wait_status(client) != 0 { fail("blob SDK client workflow"); }
    if wait_status(svc) != 0 { fail("blob service shutdown"); }
    cleanup_task(svc, svc_as);
    cleanup_task(client, client_as);
    delete_cap(client_send, "delete derived blob client send");
    delete_cap(ep, "delete blob endpoint");
    done("ordinary SDK client shares derived frame with separate service, observes in-place writes, returns frame to bank");
}

#[cfg(aista_uart_rx_suite)]
fn test_external_uart_rx_interrupt() {
    // QEMU's dedicated RX controller injects bytes only after this task has
    // armed the 16550 and announced readiness. No syscall carries host input:
    // each byte crosses the device MMIO page, and the waking edges are real
    // PLIC source 10 interrupts delegated as a notification capability.
    let irq = must(syscall(SYS_IRQ_CREATE, AUTH, 10, 0, 0), "create RX UART irq");
    let as_h = as_create();
    let mmio = must(
        syscall(SYS_MMIO_CREATE, AUTH, 0x1000_0000, 1, 0),
        "create RX UART MMIO",
    );
    expect_eq(
        syscall(SYS_MMIO_MAP, as_h, mmio, 0x3000_0000, PROT_READ | PROT_WRITE),
        0,
        "map UART into RX driver",
    );
    let tcb = load_into(as_h, UART_RX_DRIVER_IMG, 0);
    expect_eq(
        syscall(SYS_CAP_GRANT, tcb, 0, irq, RIGHT_WAIT),
        0,
        "grant RX notification at driver slot 0",
    );
    start_task(tcb, "start external RX UART driver");
    if wait_status(tcb) != 0 {
        fail("external RX UART driver did not exit cleanly");
    }
    cleanup_task(tcb, as_h);
    delete_cap(mmio, "delete RX UART MMIO");
    delete_cap(irq, "delete RX UART irq binding");
    done("host-injected UART bytes woke U-mode driver through delegated PLIC IRQ, echo verified");
}

fn test_invalid_syscall_matrix() {
    // Every handle here is far outside the small fixed capability table, so
    // the kernel must reject before dereferencing any attacker-controlled
    // pointer or length. The LCG is deliberately fixed for reproducibility;
    // this is a contract test, not a substitute for a kernel fuzzer.
    const CALLS: [usize; 15] = [
        SYS_DERIVE,
        SYS_FRAME_ALLOC,
        SYS_FRAME_WRITE,
        SYS_MAP,
        SYS_UNMAP,
        SYS_PROTECT,
        SYS_TASK_CREATE,
        SYS_TASK_START,
        SYS_TASK_WAIT,
        SYS_NOTIFY_CREATE,
        SYS_NOTIFY_SIGNAL,
        SYS_NOTIFY_WAIT,
        SYS_IRQ_CREATE,
        SYS_NOTIFY_ACK,
        0x7fff_ffff,
    ];
    const POINTERS: [usize; 7] = [
        0,
        1,
        PAGE - 1,
        KERNEL_PROBE_ADDR,
        CODE_BASE,
        usize::MAX,
        usize::MAX - PAGE + 2,
    ];
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for _ in 0..5000 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let call = CALLS[(state as usize) % CALLS.len()];
        let handle = 0x1_0000usize + ((state >> 8) as usize & 0xffff);
        let ptr = POINTERS[((state >> 24) as usize) % POINTERS.len()];
        let len = ((state >> 32) as usize) ^ (state as usize);
        let flags = (state >> 16) as usize;
        let rc = syscall(call, handle, ptr, len, flags);
        if rc >= 0 {
            fail("invalid-handle syscall unexpectedly succeeded");
        }
        if call == 0x7fff_ffff && rc != ERR_NOSYS {
            fail("unknown syscall must return ERR_NOSYS");
        }
    }
    // Valid source capability, reserved high bits in the requested rights
    // mask. Truncating to 32 bits would accidentally accept the low subset.
    let oversized = (1usize << 32) | RIGHT_ALLOC_TASK;
    expect_eq(
        syscall(SYS_DERIVE, AUTH, oversized, 0, 0),
        ERR_INVAL,
        "derive must reject rights above bit 31",
    );
    let f = must(syscall(SYS_FRAME_ALLOC, AUTH, 0, 0, 0), "frame for bad-copy test");
    expect_eq(
        syscall(SYS_FRAME_WRITE, f, usize::MAX, 8, 0),
        ERR_FAULT,
        "frame write must reject wrapped user pointer range",
    );
    delete_cap(f, "delete frame after bad-copy test");
    // CAP_GRANT must validate the whole requested mask before touching the
    // destination slot. The legal retry proves the rejected request consumed
    // nothing (slot 0 is still free and the child remains startable).
    let c = load_task(CHILD_IMG, 42);
    expect_eq(
        syscall(SYS_CAP_GRANT, c.1, 0, AUTH, oversized),
        ERR_INVAL,
        "grant must reject rights above bit 31",
    );
    expect_eq(
        syscall(SYS_CAP_GRANT, c.1, 0, AUTH, RIGHT_ALLOC_TASK),
        0,
        "grant legal subset after rejected oversized request",
    );
    start_task(c.1, "start child after grant validation");
    if wait_status(c.1) != status_exit(42) {
        fail("child status after grant validation");
    }
    cleanup_task(c.1, c.0);
    done("5000 invalid syscall argument combinations plus valid-handle bad copies rejected");
}

fn test_cap_slot_exhaustion_rolls_back() {
    // Fill init's capability table with frame capabilities. The allocation
    // that cannot obtain a capability slot must return the freshly allocated
    // frame to the page allocator. After deleting the frames, every slot and
    // page must be reusable.
    let mut held = [0usize; 64];
    let mut count = 0usize;
    loop {
        let rc = syscall(SYS_FRAME_ALLOC, AUTH, 0, 0, 0);
        if rc < 0 {
            expect_eq(rc, ERR_NOMEM, "frame allocation exhaustion");
            break;
        }
        if count == held.len() {
            fail("frame capability table did not exhaust");
        }
        held[count] = rc as usize;
        count += 1;
    }
    if count < 32 {
        fail("unexpectedly few frame capabilities available");
    }
    for i in 0..count {
        delete_cap(held[i], "delete exhausted frame cap");
    }
    let probe = syscall(SYS_FRAME_ALLOC, AUTH, 0, 0, 0);
    if probe < 0 {
        fail("frame allocation did not recover after rollback");
    }
    delete_cap(probe as usize, "delete recovery probe");
    done("capability-slot exhaustion rollback and reuse");
}

#[cfg(aista_bench_suite)]
fn run_parallel_case(workers: usize) {
    let mut endpoints = [0usize; 4];
    let mut sends = [0usize; 4];
    let mut clients = [(0usize, 0usize); 4];
    let mut servers = [(0usize, 0usize); 4];
    let ready = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "parallel ready notify");
    let go = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "parallel go notify");
    for i in 0..workers {
        let ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "parallel endpoint");
        endpoints[i] = ep;
        let (sas, st) = load_task(BENCH_PARALLEL_IMG, 16);
        servers[i] = (sas, st);
        expect_eq(syscall(SYS_CAP_GRANT, st, 0, ep, RIGHT_RECV), 0, "parallel server recv cap");
        sends[i] = must(syscall(SYS_DERIVE, ep, RIGHT_SEND, 0, 0), "parallel client send cap");
        let (cas, ct) = load_task(BENCH_PARALLEL_IMG, i);
        clients[i] = (cas, ct);
        expect_eq(syscall(SYS_CAP_GRANT, ct, 0, sends[i], RIGHT_SEND), 0, "parallel client send grant");
        expect_eq(syscall(SYS_CAP_GRANT, ct, 1, go, RIGHT_NOTIFY | RIGHT_WAIT), 1, "parallel client go grant");
        expect_eq(syscall(SYS_CAP_GRANT, ct, 2, ready, RIGHT_NOTIFY), 2, "parallel client ready grant");
    }
    for i in 0..workers { start_task(servers[i].1, "parallel server start"); }
    for i in 0..workers { start_task(clients[i].1, "parallel client start"); }
    let mask = (1u64 << workers) - 1;
    let mut seen = 0u64;
    while seen != mask {
        let mut ready_word = 0u64;
        expect_eq(syscall(SYS_NOTIFY_WAIT_MASK, ready, &mut ready_word as *mut u64 as usize, mask as usize, 0), 0, "parallel ready barrier");
        seen |= ready_word & mask;
    }
    let start = syscall(SYS_RDTIME, 0, 0, 0, 0) as u64;
    expect_eq(syscall(SYS_NOTIFY_SIGNAL, go, mask as usize, 0, 0), 0, "parallel go signal");
    for i in 0..workers { if wait_status(clients[i].1) != 0 { fail("parallel client workflow"); } }
    for i in 0..workers { if wait_status(servers[i].1) != 0 { fail("parallel server shutdown"); } }
    let elapsed = (syscall(SYS_RDTIME, 0, 0, 0, 0) as u64).wrapping_sub(start);
    log("BENCH_PARALLEL workers="); log_dec(workers);
    log(" calls="); log_dec(workers * 128);
    log(" span_ticks="); log_dec(elapsed as usize);
    log(" calls_per_sec="); log_dec((workers as u128 * 128 * 10_000_000 / elapsed.max(1) as u128) as usize);
    log("\n");
    for i in 0..workers {
        cleanup_task(clients[i].1, clients[i].0);
        cleanup_task(servers[i].1, servers[i].0);
        delete_cap(sends[i], "delete parallel send cap");
        delete_cap(endpoints[i], "delete parallel endpoint cap");
    }
    delete_cap(go, "delete parallel go notify");
    delete_cap(ready, "delete parallel ready notify");
}

#[cfg(aista_bench_suite)]
fn test_user_benchmark_parallel() {
    run_parallel_case(1);
    run_parallel_case(4);
    log("aista: bench-parallel-done\n");
}

#[cfg(aista_bench_suite)]
fn test_user_benchmark_ipc() {
    let ep = must(syscall(SYS_ENDPOINT, AUTH, 0, 0, 0), "bench ipc endpoint");
    let note = must(syscall(SYS_NOTIFY_CREATE, AUTH, 0, 0, 0), "bench notify");
    let (server_as, server) = load_task(BENCH_IPC_IMG, 1);
    expect_eq(syscall(SYS_CAP_GRANT, server, 0, ep, RIGHT_RECV), 0, "grant benchmark service receive");
    let client_send = must(syscall(SYS_DERIVE, ep, RIGHT_SEND, 0, 0), "derive benchmark client send");
    let (client_as, client) = load_task(BENCH_IPC_IMG, 0);
    expect_eq(syscall(SYS_CAP_GRANT, client, 0, client_send, RIGHT_SEND), 0, "grant benchmark client send");
    expect_eq(syscall(SYS_CAP_GRANT, client, 1, note, RIGHT_NOTIFY | RIGHT_WAIT), 1, "grant benchmark client notification");
    start_task(server, "benchmark echo service start");
    start_task(client, "benchmark client start");
    if wait_status(client) != 0 { fail("benchmark client workflow"); }
    if wait_status(server) != 0 { fail("benchmark echo service shutdown"); }
    cleanup_task(server, server_as);
    cleanup_task(client, client_as);
    delete_cap(client_send, "delete benchmark client send");
    delete_cap(note, "delete benchmark notification");
    delete_cap(ep, "delete benchmark endpoint");
    log("aista: bench-ipc-done\n");
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(_arg: usize) -> ! {
    log("init: user mode online\n");
    let hart = syscall(SYS_HARTID, 0, 0, 0, 0);
    log("init: running on hart ");
    log_dec(hart as usize);
    log("\n");

    test_rights_and_echo();
    test_capability_revoke_tree();
    test_accounting_observation();
    test_hardening_and_pt_reclaim();
    test_untyped_and_memory_service();
    test_zero_copy_multi_frame_ring();
    test_preemption_pair();
    test_task_affinity_contract();
    test_scheduler_policy();
    test_fault_probes();
    test_task_lifecycle();
    test_notifications_and_cross_task_revoke();
    test_memory_and_reclaim();
    test_cap_slot_exhaustion_rolls_back();
    test_irq_bookkeeping();
    test_notification_masks_and_multi_waiter();
    test_call_and_one_shot_reply();
    test_message_capability_transfer();
    test_shared_frame_zero_copy();
    test_targeted_stale_tlb();
    test_shared_frame_independent_spaces();
    test_task_wait_cycle_rejected();
    test_frame_donation_and_reuse();
    test_invalid_syscall_matrix();
    test_mmio_capability_and_user_uart();
    test_interrupt_driven_user_uart();
    test_dma_addr_capability_boundary();
    test_user_elf64_loader();
    test_registry_and_persistent_uart_service();
    #[cfg(aista_virtio_suite)]
    test_virtio_blk_dma_driver();
    #[cfg(aista_uart_rx_suite)]
    test_external_uart_rx_interrupt();
    test_sdk_kv_service_and_recovery();
    test_blob_sdk_zero_copy_shared_frame();
    #[cfg(aista_fault_suite)]
    test_injected_reply_receive_retry();
    #[cfg(aista_migrate_suite)]
    test_cooperative_task_migration();
    #[cfg(aista_migrate_suite)]
    test_forced_migration_and_stale_tlb();
    #[cfg(aista_random_suite)]
    test_capability_slot_churn();
    #[cfg(aista_random_suite)]
    test_randomized_syscall_storm();
    #[cfg(aista_random_suite)]
    test_smp_legal_mutation_fuzz();
    #[cfg(aista_bench_suite)]
    test_user_benchmark_ipc();
    #[cfg(aista_bench_suite)]
    test_user_benchmark_parallel();

    log("init: all checks passed\n");
    exit(0)
}
