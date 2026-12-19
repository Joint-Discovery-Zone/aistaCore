//! Repeatable in-guest microbenchmarks over ordinary U-mode SDK calls.
//! arg 0 is the RPC client; arg 1 is the echo service. The virtual timebase is
//! read through SYS_RDTIME, so no direct CSR access is required in user mode.
#![no_std]
#![no_main]

#[path = "aista_sdk.rs"]
mod sdk;

use core::panic::PanicInfo;
use sdk::{exit, hart_id, log, log_dec, time_ticks, yield_now, Cap, Client, Message, Notification, Receiver, Sender, Server};

const SAMPLES: usize = 256;
const LOOP_ITERS: usize = 4096;
const RPC_MAGIC: u64 = 0x4245_4e43_4852_5043;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! { log("bench_ipc: panic\n"); exit(99) }

fn measurement(name: &str, total_ticks: u64, count: u64) {
    log("BENCH "); log(name);
    log(" count="); log_dec(count as usize);
    log(" total_ticks="); log_dec(total_ticks as usize);
    log(" mticks_per_op="); log_dec((total_ticks as u128 * 1000 / count as u128) as usize);
    log(" ns_per_op="); log_dec((total_ticks as u128 * 100 / count as u128) as usize);
    log("\n");
}

fn simple_loops() {
    // A real ecall with no side effects measures the trap/dispatch/return path.
    let mut sink = 0u64;
    let start = time_ticks();
    for _ in 0..LOOP_ITERS { sink = sink.wrapping_add(hart_id() as u64); }
    let total = time_ticks().wrapping_sub(start);
    core::hint::black_box(sink);
    measurement("empty_syscall_hartid", total, LOOP_ITERS as u64);

    // Signal is immediately consumable, so this measures notification syscalls
    // without contention or sleeping, not a blocked wake-up.
    let note = Notification::from_cap(Cap::from_raw(1));
    let mut bits = 0u64;
    let start = time_ticks();
    for _ in 0..LOOP_ITERS {
        if note.signal(1).is_err() { exit(31); }
        match note.wait(1) { Ok(v) => bits ^= v, Err(_) => exit(32) }
    }
    let total = time_ticks().wrapping_sub(start);
    core::hint::black_box(bits);
    measurement("notify_signal_wait_immediate_pair", total, LOOP_ITERS as u64);

    // The peer is blocked before this phase, so yield mostly exercises the
    // no-other-ready-task scheduler path rather than a peer context switch.
    let start = time_ticks();
    for _ in 0..LOOP_ITERS { if yield_now().is_err() { exit(33); } }
    let total = time_ticks().wrapping_sub(start);
    measurement("yield_no_other_ready", total, LOOP_ITERS as u64);
}

fn rpc_client() -> ! {
    simple_loops();
    let client = Client::new(Sender::from_cap(Cap::from_raw(0)));
    // The loader maps file-backed PT_LOAD bytes only; keep the latency ring on
    // the client stack so it needs no writable .bss segment.
    let mut samples = [0u64; SAMPLES];
    let mut total = 0u64;
    let mut same_hart = 0usize;
    let mut cross_hart = 0usize;
    for i in 0..SAMPLES {
        let request = Message::new([RPC_MAGIC, i as u64, 0, 0]);
        let caller_hart = hart_id();
        let start = time_ticks();
        let reply = match client.call(&request) { Ok(m) => m, Err(_) => exit(40) };
        let elapsed = time_ticks().wrapping_sub(start);
        if reply.words[0] != (RPC_MAGIC ^ i as u64) || reply.words[1] != i as u64 { exit(41); }
        if reply.words[2] as usize == caller_hart { same_hart += 1; } else { cross_hart += 1; }
        samples[i] = elapsed;
        total = total.wrapping_add(elapsed);
    }
    for i in 1..SAMPLES {
        let key = samples[i];
        let mut j = i;
        while j > 0 && samples[j - 1] > key { samples[j] = samples[j - 1]; j -= 1; }
        samples[j] = key;
    }
    log("BENCH call_reply count="); log_dec(SAMPLES);
    log(" total_ticks="); log_dec(total as usize);
    log(" min_ticks="); log_dec(samples[0] as usize);
    log(" median_ticks="); log_dec(samples[SAMPLES / 2] as usize);
    log(" p95_ticks="); log_dec(samples[(SAMPLES * 95) / 100] as usize);
    log(" max_ticks="); log_dec(samples[SAMPLES - 1] as usize);
    log(" same_hart="); log_dec(same_hart);
    log(" cross_hart="); log_dec(cross_hart);
    log(" throughput_calls_per_sec="); log_dec((SAMPLES as u128 * 10_000_000 / total.max(1) as u128) as usize);
    log("\n");
    client.close();
    exit(0)
}

fn echo_server() -> ! {
    let server = Server::new(Receiver::from_cap(Cap::from_raw(0)), 1);
    for _ in 0..SAMPLES {
        let (request, reply) = match server.receive() { Ok(pair) => pair, Err(_) => exit(50) };
        if request.words[0] != RPC_MAGIC { exit(51); }
        let answer = Message::new([RPC_MAGIC ^ request.words[1], request.words[1], hart_id() as u64, 0]);
        if reply.send(&answer).is_err() { exit(52); }
    }
    exit(0)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    if arg == 0 { rpc_client() } else { echo_server() }
}
