//! Minimal no_std SDK for ordinary aistaCore user programs.
//!
//! Applications use capabilities, typed RPC and notifications here instead of
//! constructing syscall numbers or register arguments. The included `kv`
//! module is a worked service/client protocol built only on this SDK.
#![allow(dead_code)]

use aista_abi::*;
use core::cell::Cell;

core::arch::global_asm!(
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

fn raw(n: usize, a0: usize, a1: usize, a2: usize, a3: usize) -> isize {
    let ret: isize;
    unsafe {
        core::arch::asm!(
            "ecall",
            inlateout("a0") a0 => ret,
            in("a1") a1,
            in("a2") a2,
            in("a3") a3,
            in("a7") n,
            options(nostack)
        );
    }
    ret
}

fn raw5(n: usize, a0: usize, a1: usize, a2: usize, a3: usize, a4: usize) -> isize {
    let ret: isize;
    unsafe {
        core::arch::asm!(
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

pub type Result<T> = core::result::Result<T, Error>;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Permission,
    NoEntry,
    BadHandle,
    TryAgain,
    NoMemory,
    Fault,
    Busy,
    Invalid,
    NotSupported,
    Unknown(isize),
}

impl Error {
    fn from_rc(rc: isize) -> Error {
        match rc {
            ERR_PERM => Error::Permission,
            ERR_NOENT => Error::NoEntry,
            ERR_BADF => Error::BadHandle,
            ERR_AGAIN => Error::TryAgain,
            ERR_NOMEM => Error::NoMemory,
            ERR_FAULT => Error::Fault,
            ERR_BUSY => Error::Busy,
            ERR_INVAL => Error::Invalid,
            ERR_NOSYS => Error::NotSupported,
            other => Error::Unknown(other),
        }
    }
}

fn result(rc: isize) -> Result<()> {
    if rc == 0 { Ok(()) } else { Err(Error::from_rc(rc)) }
}

pub fn log(text: &str) {
    let _ = raw(SYS_LOG, text.as_ptr() as usize, text.len(), 0, 0);
}

pub fn log_dec(mut value: usize) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 { break; }
    }
    let _ = raw(SYS_LOG, buf[i..].as_ptr() as usize, buf.len() - i, 0, 0);
}

pub fn exit(code: usize) -> ! {
    let _ = raw(SYS_EXIT, code, 0, 0, 0);
    loop { unsafe { core::arch::asm!("ebreak") }; }
}

/// An owned, linear capability handle. Closing or transferring consumes it.
pub struct Cap {
    raw: usize,
}

impl Cap {
    pub const fn from_raw(raw: usize) -> Cap {
        Cap { raw }
    }

    pub const fn raw(&self) -> usize {
        self.raw
    }

    pub fn close(self) {
        let _ = raw(SYS_CAP_DELETE, self.raw, 0, 0, 0);
    }

    /// Transfer this capability with a one-word-bearing FIFO message to the
    /// receiver's `slot`. On failure the original capability is returned.
    pub fn send_to(self, sender: &Sender, message: &Message, slot: usize) -> core::result::Result<(), (Error, Cap)> {
        let handles = [self.raw as u64];
        let rc = raw(SYS_CAP_SEND_TAGGED, sender.cap.raw, message.as_ptr(), handles.as_ptr() as usize, 1);
        if rc == 0 {
            // The kernel consumed the handle; keep the ownership transition
            // explicit in the Rust API. The tag travels with the capability.
            core::mem::forget(self);
            let _ = slot;
            Ok(())
        } else {
            Err((Error::from_rc(rc), self))
        }
    }

    pub fn send_caps2(
        c0: Cap,
        c1: Cap,
        sender: &Sender,
        message: &Message,
    ) -> core::result::Result<(), (Error, Cap, Cap)> {
        let handles = [c0.raw as u64, c1.raw as u64];
        let rc = raw(
            SYS_CAP_SEND_TAGGED,
            sender.cap.raw,
            message.as_ptr(),
            handles.as_ptr() as usize,
            2,
        );
        if rc == 0 {
            core::mem::forget(c0);
            core::mem::forget(c1);
            Ok(())
        } else {
            Err((Error::from_rc(rc), c0, c1))
        }
    }

    pub fn derive(&self, rights: usize) -> Result<Cap> {
        let rc = raw(SYS_DERIVE, self.raw, rights, 0, 0);
        if rc < 0 { Err(Error::from_rc(rc)) } else { Ok(Cap::from_raw(rc as usize)) }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub words: [u64; 4],
}

impl Message {
    pub const fn new(words: [u64; 4]) -> Message {
        Message { words }
    }

    pub fn as_ptr(&self) -> usize {
        self.words.as_ptr() as usize
    }

    fn as_mut_ptr(&mut self) -> usize {
        self.words.as_mut_ptr() as usize
    }
}

pub fn authority() -> Cap {
    Cap::from_raw(0)
}

pub fn create_endpoint(auth: &Cap) -> Result<Cap> {
    let rc = raw(SYS_ENDPOINT, auth.raw, 0, 0, 0);
    if rc < 0 { Err(Error::from_rc(rc)) } else { Ok(Cap::from_raw(rc as usize)) }
}

pub fn create_notification(auth: &Cap) -> Result<Notification> {
    let rc = raw(SYS_NOTIFY_CREATE, auth.raw, 0, 0, 0);
    if rc < 0 { Err(Error::from_rc(rc)) } else { Ok(Notification::from_cap(Cap::from_raw(rc as usize))) }
}

/// A capability that can submit FIFO messages or synchronous calls.
pub struct Sender {
    cap: Cap,
}

impl Sender {
    pub const fn from_cap(cap: Cap) -> Sender {
        Sender { cap }
    }

    pub fn send(&self, message: &Message) -> Result<()> {
        result(raw(SYS_SEND, self.cap.raw, message.as_ptr(), 0, 0))
    }

    pub fn close(self) {
        self.cap.close()
    }
}

/// A capability that receives calls and receives capability-bearing messages.
pub struct Receiver {
    cap: Cap,
}

impl Receiver {
    pub const fn from_cap(cap: Cap) -> Receiver {
        Receiver { cap }
    }

    /// Receive a FIFO message together with exactly one transferred capability.
    /// Capability messages are nonblocking at the kernel boundary; retry with
    /// `yield_now` when the sender has not arrived yet.
    pub fn receive_cap(&self, message: &mut Message, slot: usize) -> Result<Cap> {
        let wanted = [slot as u16];
        let rc = raw(
            SYS_RECV_CAPS,
            self.cap.raw,
            message.as_mut_ptr(),
            wanted.as_ptr() as usize,
            1,
        );
        if rc == 1 {
            // RECV_CAPS installs at the requested raw destination slot and
            // advances that slot's generation. Resolve the resulting tagged
            // handle rather than wrapping the slot number as if it were new.
            let installed = raw(SYS_CAP_RESOLVE, slot, 0, 0, 0);
            if installed < 0 { Err(Error::from_rc(installed)) } else { Ok(Cap::from_raw(installed as usize)) }
        } else if rc == 0 {
            Err(Error::Invalid)
        } else {
            Err(Error::from_rc(rc))
        }
    }

    /// Receive a FIFO message carrying exactly two transferred capabilities.
    pub fn receive_caps2(&self, message: &mut Message, s0: usize, s1: usize) -> Result<(Cap, Cap)> {
        let wanted = [s0 as u16, s1 as u16];
        let rc = raw(
            SYS_RECV_CAPS,
            self.cap.raw,
            message.as_mut_ptr(),
            wanted.as_ptr() as usize,
            2,
        );
        if rc == 2 {
            let h0 = raw(SYS_CAP_RESOLVE, s0, 0, 0, 0);
            let h1 = raw(SYS_CAP_RESOLVE, s1, 0, 0, 0);
            if h0 < 0 {
                return Err(Error::from_rc(h0));
            }
            if h1 < 0 {
                return Err(Error::from_rc(h1));
            }
            Ok((Cap::from_raw(h0 as usize), Cap::from_raw(h1 as usize)))
        } else if rc >= 0 {
            Err(Error::Invalid)
        } else {
            Err(Error::from_rc(rc))
        }
    }
}

/// Snapshot fixed-pool occupancy without taking a capability.
/// Packed bytes: tasks, endpoints, notifications, address spaces, frames, arena pages.
pub fn accounting_snapshot() -> Result<u64> {
    let rc = raw(SYS_ACCOUNTING, 0, 0, 0, 0);
    if rc < 0 { Err(Error::from_rc(rc)) } else { Ok(rc as u64) }
}

/// Read the complete structured kernel resource & memory accounting snapshot.
pub fn accounting_info() -> Result<AccountingInfo> {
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
    let rc = raw(
        SYS_ACCOUNTING_INFO,
        &mut info as *mut AccountingInfo as usize,
        ACCOUNTING_INFO_SIZE,
        0,
        0,
    );
    result(rc).map(|_| info)
}

/// Read the kernel-exposed monotonic virtual timebase. This is a read-only
/// syscall so unprivileged programs need no direct access to the time CSR.
pub fn time_ticks() -> u64 {
    raw(SYS_RDTIME, 0, 0, 0, 0) as u64
}

/// Return the 0-based physical hart executing this call at the trap.
pub fn hart_id() -> usize {
    raw(SYS_HARTID, 0, 0, 0, 0) as usize
}

pub fn yield_now() -> Result<()> {
    result(raw(SYS_YIELD, 0, 0, 0, 0))
}

/// Pin or unpin a live TCB (`tcb_cap` with RIGHT_TCTL) to a physical hart
/// bitmask (`0` = any online hart). Forces immediate IPI migration if needed.
pub fn set_task_affinity(tcb: &Cap, hart_mask: usize) -> Result<()> {
    result(raw(SYS_TASK_AFFINITY, tcb.raw, hart_mask, 0, 0))
}

/// Client half of a synchronous one-shot RPC endpoint.
pub struct Client {
    sender: Sender,
}

impl Client {
    pub const fn new(sender: Sender) -> Client {
        Client { sender }
    }

    pub fn call(&self, request: &Message) -> Result<Message> {
        let mut reply = Message::new([0; 4]);
        let rc = raw(SYS_CALL, self.sender.cap.raw, request.as_ptr(), reply.as_mut_ptr(), 0);
        result(rc).map(|_| reply)
    }

    pub fn close(self) {
        self.sender.close()
    }
}

/// One-shot reply capability received with a call. Sending consumes it.
pub struct Reply {
    cap: Cap,
}

impl Reply {
    pub fn send(self, message: &Message) -> Result<()> {
        result(raw(SYS_REPLY, self.cap.raw, message.as_ptr(), 0, 0))
    }
}

/// Server half: block for a call and recover its private reply capability.
pub struct Server {
    receiver: Receiver,
    reply_slot: usize,
}

impl Server {
    pub const fn new(receiver: Receiver, reply_slot: usize) -> Server {
        Server { receiver, reply_slot }
    }

    pub fn receive(&self) -> Result<(Message, Reply)> {
        let mut request = Message::new([0; 4]);
        let rc = raw(
            SYS_RECV_REPLY,
            self.receiver.cap.raw,
            request.as_mut_ptr(),
            self.reply_slot,
            0,
        );
        if rc > 0 {
            Ok((request, Reply { cap: Cap::from_raw(rc as usize) }))
        } else if rc == 0 {
            Err(Error::Invalid)
        } else {
            Err(Error::from_rc(rc))
        }
    }
}

pub struct Notification {
    cap: Cap,
}

impl Notification {
    pub const fn from_cap(cap: Cap) -> Notification {
        Notification { cap }
    }

    pub fn derive(&self, rights: usize) -> Result<Cap> {
        self.cap.derive(rights)
    }

    pub fn signal(&self, bits: u64) -> Result<()> {
        result(raw(SYS_NOTIFY_SIGNAL, self.cap.raw, bits as usize, 0, 0))
    }

    pub fn wait(&self, bits: u64) -> Result<u64> {
        let mut word = 0u64;
        let rc = raw(SYS_NOTIFY_WAIT, self.cap.raw, &mut word as *mut u64 as usize, bits as usize, 0);
        result(rc).map(|_| word & bits)
    }

    /// Block until any bit in `mask` is available and consume only those bits.
    /// Unlike `wait`, unrelated notification bits remain pending for other waiters.
    pub fn wait_mask(&self, mask: u64) -> Result<u64> {
        let mut word = 0u64;
        let rc = raw(SYS_NOTIFY_WAIT_MASK, self.cap.raw, &mut word as *mut u64 as usize, mask as usize, 0);
        result(rc).map(|_| word & mask)
    }

    pub fn close(self) {
        self.cap.close()
    }
}

/// User-visible physical memory and address-space capabilities.
///
/// A `Frame` names physical memory independently of any mapping. A derived
/// frame can be transferred while the sender retains its own mapping. These
/// wrappers deliberately do not expose raw PPNs: sharing is by capabilities,
/// and the kernel retains the mapping and shootdown enforcement.
pub mod mem {
    use super::*;

    pub struct AddressSpace {
        cap: Cap,
    }

    impl AddressSpace {
        pub fn create(auth: &Cap) -> Result<AddressSpace> {
            let rc = raw(SYS_AS_CREATE, auth.raw(), 0, 0, 0);
            if rc < 0 { Err(Error::from_rc(rc)) } else { Ok(AddressSpace { cap: Cap::from_raw(rc as usize) }) }
        }

        pub fn from_cap(cap: Cap) -> AddressSpace {
            AddressSpace { cap }
        }

        pub fn close(self) {
            self.cap.close();
        }
    }

    pub struct Frame {
        cap: Cap,
    }

    impl Frame {
        /// Allocate one zero-filled frame using an authority with ALLOC_FRAME.
        pub fn allocate(authority: &Cap) -> Result<Frame> {
            let rc = raw(SYS_FRAME_ALLOC, authority.raw(), 0, 0, 0);
            if rc < 0 { Err(Error::from_rc(rc)) } else { Ok(Frame { cap: Cap::from_raw(rc as usize) }) }
        }

        pub fn from_cap(cap: Cap) -> Frame {
            Frame { cap }
        }

        /// Derive a narrower frame capability, for example read-only for a
        /// consumer that should observe but not modify shared data.
        pub fn derive(&self, rights: usize) -> Result<Frame> {
            self.cap.derive(rights).map(|cap| Frame { cap })
        }

        pub fn map(&self, space: &AddressSpace, va: usize, protection: usize) -> Result<()> {
            result(raw(SYS_MAP, space.cap.raw(), self.cap.raw(), va, protection))
        }

        /// Remove a mapping from an address space. The kernel completes remote
        /// TLB invalidation before a final frame reference can be reclaimed.
        pub fn unmap(&self, space: &AddressSpace, va: usize) -> Result<()> {
            result(raw(SYS_UNMAP, space.cap.raw(), va, 0, 0))
        }

        pub fn protect(&self, space: &AddressSpace, va: usize, protection: usize) -> Result<()> {
            result(raw(SYS_PROTECT, space.cap.raw(), va, protection, 0))
        }

        /// Transfer this allocation to the kernel's reusable bank. Fails with
        /// Busy if any alias or live mapping still pins the frame.
        pub fn donate(self) -> core::result::Result<(), (Error, Frame)> {
            let rc = raw(SYS_FRAME_DONATE, self.cap.raw(), 0, 0, 0);
            if rc == 0 { Ok(()) } else { Err((Error::from_rc(rc), self)) }
        }

        /// Transfer this frame capability to a receiver while consuming the
        /// handle. On failure, ownership is returned without closing it.
        pub fn send_to(self, sender: &Sender, message: &Message, slot: usize) -> core::result::Result<(), (Error, Frame)> {
            match self.cap.send_to(sender, message, slot) {
                Ok(()) => Ok(()),
                Err((error, cap)) => Err((error, Frame { cap })),
            }
        }

        pub fn close(self) {
            self.cap.close();
        }

        pub fn into_cap(self) -> Cap {
            self.cap
        }
    }
}

/// User-supplied Untyped memory capability wrapper (`KIND_UNTYPED`).
pub mod untyped {
    use super::*;

    pub struct Untyped {
        cap: Cap,
    }

    impl Untyped {
        pub fn create(auth: &Cap, pages: usize) -> Result<Untyped> {
            let rc = raw(SYS_UNTYPED_CREATE, auth.raw(), pages, 0, 0);
            if rc < 0 {
                Err(Error::from_rc(rc))
            } else {
                Ok(Untyped { cap: Cap::from_raw(rc as usize) })
            }
        }

        pub const fn from_cap(cap: Cap) -> Untyped {
            Untyped { cap }
        }

        pub fn split(&self, pages: usize) -> Result<Untyped> {
            let rc = raw(SYS_UNTYPED_RETYPE, self.cap.raw(), OBJ_UNTYPED, pages, 0);
            if rc < 0 {
                Err(Error::from_rc(rc))
            } else {
                Ok(Untyped { cap: Cap::from_raw(rc as usize) })
            }
        }

        pub fn retype_frame(&self) -> Result<mem::Frame> {
            let rc = raw(SYS_UNTYPED_RETYPE, self.cap.raw(), OBJ_FRAME, 0, 0);
            if rc < 0 {
                Err(Error::from_rc(rc))
            } else {
                Ok(mem::Frame::from_cap(Cap::from_raw(rc as usize)))
            }
        }

        pub fn retype_endpoint(&self) -> Result<Cap> {
            let rc = raw(SYS_UNTYPED_RETYPE, self.cap.raw(), OBJ_ENDPOINT, 0, 0);
            if rc < 0 {
                Err(Error::from_rc(rc))
            } else {
                Ok(Cap::from_raw(rc as usize))
            }
        }

        pub fn retype_notification(&self) -> Result<Notification> {
            let rc = raw(SYS_UNTYPED_RETYPE, self.cap.raw(), OBJ_NOTIFICATION, 0, 0);
            if rc < 0 {
                Err(Error::from_rc(rc))
            } else {
                Ok(Notification::from_cap(Cap::from_raw(rc as usize)))
            }
        }

        pub fn retype_address_space(&self) -> Result<mem::AddressSpace> {
            let rc = raw(SYS_UNTYPED_RETYPE, self.cap.raw(), OBJ_AS, 0, 0);
            if rc < 0 {
                Err(Error::from_rc(rc))
            } else {
                Ok(mem::AddressSpace::from_cap(Cap::from_raw(rc as usize)))
            }
        }

        pub fn revoke_children(&self) -> Result<()> {
            result(raw(SYS_REVOKE, self.cap.raw(), 0, 0, 0))
        }

        pub fn close(self) {
            self.cap.close();
        }
    }
}

/// Lock-free SPSC multi-frame zero-copy shared ring buffer built purely in
/// user mode on top of `Frame` mappings and a `Notification` doorbell.
pub mod ring {
    use core::sync::atomic::{AtomicU64, Ordering};

    pub const RING_MAGIC: u64 = 0x5249_4e47_5631_0001;
    pub const RING_SLOTS: usize = 4;
    pub const SLOT_BYTES: usize = 4096;
    pub const DOORBELL_DATA: u64 = 1 << 0;
    pub const DOORBELL_SPACE: u64 = 1 << 1;

    #[repr(C)]
    pub struct SlotMeta {
        pub len: u32,
        pub checksum: u32,
        pub seq: u64,
    }

    #[repr(C)]
    pub struct RingControl {
        pub magic: u64,
        pub slots: u64,
        pub head: AtomicU64,
        pub tail: AtomicU64,
        pub meta: [SlotMeta; RING_SLOTS],
    }

    impl RingControl {
        /// Initialize the shared ring control page (producer side before sharing).
        pub unsafe fn init(ptr: *mut RingControl) {
            core::ptr::write_volatile(&mut (*ptr).magic, RING_MAGIC);
            core::ptr::write_volatile(&mut (*ptr).slots, RING_SLOTS as u64);
            (*ptr).head.store(0, Ordering::Relaxed);
            (*ptr).tail.store(0, Ordering::Release);
        }

        /// Try to claim the next writable slot index `(seq, slot_idx)`.
        pub fn try_produce_slot(&self) -> Option<(u64, usize)> {
            let head = self.head.load(Ordering::Relaxed);
            let tail = self.tail.load(Ordering::Acquire);
            if head.wrapping_sub(tail) >= RING_SLOTS as u64 {
                return None;
            }
            Some((head, (head as usize) % RING_SLOTS))
        }

        /// Publish the filled slot `seq` to the consumer with Release ordering.
        pub fn commit_produce(&self, seq: u64, len: u32, checksum: u32) {
            let idx = (seq as usize) % RING_SLOTS;
            unsafe {
                let m = (&self.meta[idx] as *const SlotMeta) as *mut SlotMeta;
                core::ptr::write_volatile(&mut (*m).len, len);
                core::ptr::write_volatile(&mut (*m).checksum, checksum);
                core::ptr::write_volatile(&mut (*m).seq, seq);
            }
            self.head.store(seq.wrapping_add(1), Ordering::Release);
        }

        /// Try to observe the next readable slot `(seq, slot_idx, len, checksum)`.
        pub fn try_consume_slot(&self) -> Option<(u64, usize, u32, u32)> {
            let tail = self.tail.load(Ordering::Relaxed);
            let head = self.head.load(Ordering::Acquire);
            if head == tail {
                return None;
            }
            let idx = (tail as usize) % RING_SLOTS;
            let (len, checksum) = unsafe {
                let m = &self.meta[idx] as *const SlotMeta;
                (
                    core::ptr::read_volatile(&(*m).len),
                    core::ptr::read_volatile(&(*m).checksum),
                )
            };
            Some((tail, idx, len, checksum))
        }

        /// Release consumed slot `seq` back to the producer with Release ordering.
        pub fn commit_consume(&self, seq: u64) {
            self.tail.store(seq.wrapping_add(1), Ordering::Release);
        }
    }
}

pub mod kv {
    //! Example resource service interface: a small fixed-capacity key/value
    //! store accessed through typed RPC. All methods are ordinary SDK calls.
    use super::*;

    pub const MAGIC: u64 = 0x4b56_5344_4b31_0001;
    pub const CAPACITY: usize = 8;
    const OP_PUT: u8 = 1;
    const OP_GET: u8 = 2;
    const OP_DELETE: u8 = 3;
    const OP_PING: u8 = 4;
    const OP_SHUTDOWN: u8 = 5;
    const ST_OK: u64 = 0;
    const ST_NOT_FOUND: u64 = 2;
    const ST_FULL: u64 = 3;
    const ST_BAD: u64 = 4;

    enum ReplyStatus {
        Ok(u64),
        NotFound,
        Full,
    }

    #[derive(Copy, Clone)]
    struct Entry {
        key: u64,
        value: u64,
    }

    /// Service-side store policy, independent from transport and SDK.
    pub struct KvStore {
        entries: [Entry; CAPACITY],
        len: usize,
    }

    impl KvStore {
        pub const fn new() -> KvStore {
            KvStore { entries: [Entry { key: 0, value: 0 }; CAPACITY], len: 0 }
        }

        fn position(&self, key: u64) -> Option<usize> {
            let mut i = 0;
            while i < self.len {
                if self.entries[i].key == key { return Some(i); }
                i += 1;
            }
            None
        }

        fn response(code: u64, status: u64, value: u64) -> Message {
            Message::new([MAGIC, code, status, value])
        }

        /// Apply one validated request. The boolean asks the transport loop to
        /// stop only after its reply has been delivered.
        pub fn handle(&mut self, request: &Message) -> (Message, bool) {
            let words = request.words;
            let code = words[1];
            let op = (code & 0xff) as u8;
            if words[0] != MAGIC || op == 0 || words[1] >> 8 == 0 {
                return (Self::response(code, ST_BAD, 0), false);
            }
            let key = words[2];
            match op {
                OP_PUT => {
                    if key == 0 {
                        return (Self::response(code, ST_BAD, 0), false);
                    }
                    if let Some(i) = self.position(key) {
                        self.entries[i].value = words[3];
                        (Self::response(code, ST_OK, 0), false)
                    } else if self.len == CAPACITY {
                        (Self::response(code, ST_FULL, 0), false)
                    } else {
                        self.entries[self.len] = Entry { key, value: words[3] };
                        self.len += 1;
                        (Self::response(code, ST_OK, 0), false)
                    }
                }
                OP_GET => match self.position(key) {
                    Some(i) => (Self::response(code, ST_OK, self.entries[i].value), false),
                    None => (Self::response(code, ST_NOT_FOUND, 0), false),
                },
                OP_DELETE => match self.position(key) {
                    Some(i) => {
                        let old = self.entries[i].value;
                        let mut j = i;
                        while j + 1 < self.len {
                            self.entries[j] = self.entries[j + 1];
                            j += 1;
                        }
                        self.len -= 1;
                        (Self::response(code, ST_OK, old), false)
                    }
                    None => (Self::response(code, ST_NOT_FOUND, 0), false),
                },
                OP_PING => (Self::response(code, ST_OK, CAPACITY as u64), false),
                OP_SHUTDOWN => (Self::response(code, ST_OK, 0), true),
                _ => (Self::response(code, ST_BAD, 0), false),
            }
        }
    }

    /// Typed client. A handle names exactly one service incarnation: if that
    /// server dies, calls fail and the caller must replace this object.
    pub struct KvClient {
        rpc: Client,
        next_nonce: Cell<u64>,
    }

    impl KvClient {
        pub const fn new(sender: Sender) -> KvClient {
            KvClient { rpc: Client::new(sender), next_nonce: Cell::new(1) }
        }

        fn request(&self, op: u8, key: u64, value: u64) -> Result<ReplyStatus> {
            let nonce = self.next_nonce.get();
            self.next_nonce.set(nonce.wrapping_add(1).max(1));
            let code = op as u64 | nonce << 8;
            let reply = self.rpc.call(&Message::new([MAGIC, code, key, value]))?;
            let words = reply.words;
            if words[0] != MAGIC || words[1] != code {
                return Err(Error::Invalid);
            }
            match words[2] {
                ST_OK => Ok(ReplyStatus::Ok(words[3])),
                ST_NOT_FOUND => Ok(ReplyStatus::NotFound),
                ST_FULL => Ok(ReplyStatus::Full),
                _ => Err(Error::Invalid),
            }
        }

        /// Returns the capacity advertised by the live service.
        pub fn ping(&self) -> Result<usize> {
            match self.request(OP_PING, 0, 0)? {
                ReplyStatus::Ok(v) if v as usize <= CAPACITY => Ok(v as usize),
                _ => Err(Error::Invalid),
            }
        }

        pub fn put(&self, key: u64, value: u64) -> Result<()> {
            match self.request(OP_PUT, key, value)? {
                ReplyStatus::Ok(_) => Ok(()),
                ReplyStatus::Full => Err(Error::Busy),
                _ => Err(Error::Invalid),
            }
        }

        pub fn get(&self, key: u64) -> Result<Option<u64>> {
            match self.request(OP_GET, key, 0)? {
                ReplyStatus::Ok(v) => Ok(Some(v)),
                ReplyStatus::NotFound => Ok(None),
                _ => Err(Error::Invalid),
            }
        }

        pub fn delete(&self, key: u64) -> Result<bool> {
            match self.request(OP_DELETE, key, 0)? {
                ReplyStatus::Ok(_) => Ok(true),
                ReplyStatus::NotFound => Ok(false),
                _ => Err(Error::Invalid),
            }
        }

        pub fn shutdown(&self) -> Result<()> {
            match self.request(OP_SHUTDOWN, 0, 0)? {
                ReplyStatus::Ok(_) => Ok(()),
                _ => Err(Error::Invalid),
            }
        }

        /// Consume this exact service handle without affecting other clients.
        pub fn close(self) {
            self.rpc.close()
        }
    }
}

pub mod audit {
    //! A second small service used to demonstrate service-to-service RPC. The
    //! KV server holds a send capability to this endpoint and records each
    //! accepted request before applying its local store policy.
    use super::*;

    pub const MAGIC: u64 = 0x4155_4453_4155_4431;
    const OP_RECORD: u8 = 1;
    const OP_COUNT: u8 = 2;
    const OP_PING: u8 = 3;
    const OP_SHUTDOWN: u8 = 4;
    const ST_OK: u64 = 0;
    const ST_BAD: u64 = 4;

    /// Fixed-size service state: monotonic count of recorded KV requests.
    pub struct AuditLog {
        count: u64,
    }

    impl AuditLog {
        pub const fn new() -> AuditLog {
            AuditLog { count: 0 }
        }

        fn response(code: u64, status: u64, value: u64) -> Message {
            Message::new([MAGIC, code, status, value])
        }

        /// Validate and apply one request. No allocation or kernel policy is
        /// involved; the response is delivered before a requested shutdown.
        pub fn handle(&mut self, request: &Message) -> (Message, bool) {
            let words = request.words;
            let code = words[1];
            let op = (code & 0xff) as u8;
            if words[0] != MAGIC || op == 0 || code >> 8 == 0 {
                return (Self::response(code, ST_BAD, 0), false);
            }
            let kind = words[2];
            let key = words[3];
            match op {
                OP_RECORD => {
                    if kind == 0 || kind > 5 {
                        return (Self::response(code, ST_BAD, 0), false);
                    }
                    self.count = self.count.wrapping_add(1);
                    if self.count == 0 {
                        return (Self::response(code, ST_BAD, 0), false);
                    }
                    (Self::response(code, ST_OK, self.count), false)
                }
                OP_COUNT if kind == 0 && key == 0 => {
                    (Self::response(code, ST_OK, self.count), false)
                }
                OP_PING if kind == 0 && key == 0 => {
                    (Self::response(code, ST_OK, self.count), false)
                }
                OP_SHUTDOWN if kind == 0 && key == 0 => {
                    (Self::response(code, ST_OK, self.count), true)
                }
                _ => (Self::response(code, ST_BAD, 0), false),
            }
        }
    }

    /// Typed client for the audit service. Like every KV handle this names one
    /// service incarnation; requests never silently switch to another server.
    pub struct AuditClient {
        rpc: Client,
        next_nonce: Cell<u64>,
    }

    impl AuditClient {
        pub const fn new(sender: Sender) -> AuditClient {
            AuditClient { rpc: Client::new(sender), next_nonce: Cell::new(1) }
        }

        fn request(&self, op: u8, kind: u64, key: u64) -> Result<u64> {
            let nonce = self.next_nonce.get();
            self.next_nonce.set(nonce.wrapping_add(1).max(1));
            let code = op as u64 | nonce << 8;
            let reply = self.rpc.call(&Message::new([MAGIC, code, kind, key]))?;
            let words = reply.words;
            if words[0] != MAGIC || words[1] != code {
                return Err(Error::Invalid);
            }
            if words[2] == ST_OK { Ok(words[3]) } else { Err(Error::Invalid) }
        }

        /// Record one KV operation kind (1..=5) and key; returns the new count.
        pub fn record(&self, kind: u8, key: u64) -> Result<u64> {
            self.request(OP_RECORD, kind as u64, key)
        }

        pub fn count(&self) -> Result<u64> {
            self.request(OP_COUNT, 0, 0)
        }

        pub fn ping(&self) -> Result<u64> {
            self.request(OP_PING, 0, 0)
        }

        pub fn shutdown(&self) -> Result<u64> {
            self.request(OP_SHUTDOWN, 0, 0)
        }

        pub fn close(self) {
            self.rpc.close()
        }
    }
}
