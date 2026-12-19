//! Independent RPC pairs, measured from a shared start barrier to all replies.
//! Build with AISTA_BENCH_SUITE. No affinity is assumed: placement is reported
//! from actual trap-visible hart ids and may change between calls.
#![no_std]
#![no_main]
#[path = "aista_sdk.rs"]
mod sdk;
use core::panic::PanicInfo;
use sdk::{exit, hart_id, log, log_dec, time_ticks, Cap, Client, Message, Notification, Receiver, Sender, Server};

const SAMPLES: usize = 128;
const MAGIC: u64 = 0x5041_5241_4c4c_454c;
#[panic_handler]
fn panic(_: &PanicInfo) -> ! { log("bench_parallel: panic\n"); exit(99) }

struct Line { buf: [u8; 192], len: usize }
impl Line {
    fn new() -> Self { Line { buf: [0; 192], len: 0 } }
    fn text(&mut self, s: &str) { for b in s.as_bytes() { if self.len < self.buf.len() { self.buf[self.len] = *b; self.len += 1; } } }
    fn dec(&mut self, mut n: usize) {
        let mut digits = [0u8; 20]; let mut count = 0;
        if n == 0 { self.text("0"); return; }
        while n != 0 { digits[count] = b'0' + (n % 10) as u8; n /= 10; count += 1; }
        while count != 0 { count -= 1; if self.len < self.buf.len() { self.buf[self.len] = digits[count]; self.len += 1; } }
    }
    fn as_str(&self) -> &str { core::str::from_utf8(&self.buf[..self.len]).unwrap_or("BENCH parallel_client malformed\n") }
}

fn client(index: usize) -> ! {
    let client = Client::new(Sender::from_cap(Cap::from_raw(0)));
    let go = Notification::from_cap(Cap::from_raw(1));
    let ready = Notification::from_cap(Cap::from_raw(2));
    if ready.signal(1u64 << index).is_err() { exit(30); }
    if go.wait_mask(1u64 << index).is_err() { exit(31); }
    let mut caller_mask = 0u64;
    let mut reply_mask = 0u64;
    let mut same = 0usize;
    let mut cross = 0usize;
    let mut total = 0u64;
    for i in 0..SAMPLES {
        let caller = hart_id();
        let request = Message::new([MAGIC, i as u64, index as u64, 0]);
        let start = time_ticks();
        let reply = match client.call(&request) { Ok(m) => m, Err(_) => exit(40) };
        total = total.wrapping_add(time_ticks().wrapping_sub(start));
        let server = reply.words[2] as usize;
        if reply.words[0] != (MAGIC ^ i as u64) || reply.words[1] != i as u64 || reply.words[3] != index as u64 { exit(41); }
        caller_mask |= 1u64 << (caller as u32 & 63);
        reply_mask |= 1u64 << (server as u32 & 63);
        if pingpong_hart_ok(caller, server) { same += 1; } else { cross += 1; }
    }
    let mut line = Line::new();
    line.text("BENCH parallel_client worker="); line.dec(index);
    line.text(" count="); line.dec(SAMPLES);
    line.text(" total_ticks="); line.dec(total as usize);
    line.text(" caller_hart_mask="); line.dec(caller_mask as usize);
    line.text(" reply_hart_mask="); line.dec(reply_mask as usize);
    line.text(" same_hart="); line.dec(same);
    line.text(" cross_hart="); line.dec(cross); line.text("\n");
    log(line.as_str());
    client.close(); go.close(); ready.close(); exit(0)
}

fn pingpong_hart_ok(a: usize, b: usize) -> bool { a == b }

fn server() -> ! {
    let server = Server::new(Receiver::from_cap(Cap::from_raw(0)), 1);
    for _ in 0..SAMPLES {
        let (request, reply) = match server.receive() { Ok(pair) => pair, Err(_) => exit(50) };
        if request.words[0] != MAGIC { exit(51); }
        let answer = Message::new([MAGIC ^ request.words[1], request.words[1], hart_id() as u64, request.words[2]]);
        if reply.send(&answer).is_err() { exit(52); }
    }
    exit(0)
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(arg: usize) -> ! {
    if arg < 16 { client(arg) } else { server() }
}
