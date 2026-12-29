//! Kernel synchronization primitives with TLB-shootdown responsiveness.
//!
//! Lock hierarchy (strict total order to prevent deadlock):
//!   1. `KERNEL_RW` (either shared `read(hart)` OR exclusive `write(hart)`)
//!   2. Under `read(hart)`: at most ONE per-object `TicketLock`
//!      (`Endpoint`, `Notification`, or `Reply`)
//!   3. `SCHED_LOCK` (runqueue and per-hart current-task transitions)
//!   4. `CONSOLE_LOCK` (leaf lock inside `arch::sbi`; never acquires another)
//!
//! Every spin loop calls `crate::service_tlb_pending(hart)` so an S-mode hart
//! with interrupts masked never stalls a synchronous TLB shootdown initiator.

use crate::arch::MAX_HARTS;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Fair FIFO ticket spinlock that services pending TLB shootdowns while waiting.
pub struct TicketLock {
    next: AtomicUsize,
    serving: AtomicUsize,
}

impl TicketLock {
    pub const fn new() -> Self {
        Self {
            next: AtomicUsize::new(0),
            serving: AtomicUsize::new(0),
        }
    }

    #[inline]
    pub fn acquire(&self, hart: usize) {
        let ticket = self.next.fetch_add(1, Ordering::Relaxed);
        while self.serving.load(Ordering::Acquire) != ticket {
            crate::service_tlb_pending(hart);
            core::hint::spin_loop();
        }
    }

    #[inline]
    pub fn release(&self) {
        self.serving.fetch_add(1, Ordering::Release);
    }
}

/// Cache-line padded per-hart atomic counter to avoid false sharing between
/// concurrent read-side IPC fastpaths on different harts.
#[repr(C, align(64))]
struct AlignedAtomic {
    val: AtomicUsize,
}

impl AlignedAtomic {
    const fn new() -> Self {
        Self {
            val: AtomicUsize::new(0),
        }
    }
}

/// Zero-read-contention reader-writer lock using per-hart reader slots and a
/// Dekker `SeqCst` barrier against writers.
///
/// - `read_lock(hart)`: writes ONLY `readers[hart]` (dedicated cache line) and
///   observes `writer_active`. Zero cross-hart atomic RMW traffic during
///   parallel IPC/RPC/Notification fastpaths.
/// - `write_lock(hart)`: serializes writers with a FIFO ticket lock, publishes
///   `writer_active = true` (`SeqCst`), and waits for every other hart's
///   `readers[h] == 0` while servicing TLB shootdowns.
pub struct PerHartRwLock {
    writer_lock: TicketLock,
    writer_active: AtomicBool,
    readers: [AlignedAtomic; MAX_HARTS],
}

impl PerHartRwLock {
    pub const fn new() -> Self {
        Self {
            writer_lock: TicketLock::new(),
            writer_active: AtomicBool::new(false),
            readers: [
                AlignedAtomic::new(),
                AlignedAtomic::new(),
                AlignedAtomic::new(),
                AlignedAtomic::new(),
            ],
        }
    }

    #[inline]
    pub fn read_lock(&self, hart: usize) {
        debug_assert!(hart < MAX_HARTS);
        loop {
            crate::service_tlb_pending(hart);
            if self.writer_active.load(Ordering::Acquire) {
                core::hint::spin_loop();
                continue;
            }
            self.readers[hart].val.store(1, Ordering::SeqCst);
            if !self.writer_active.load(Ordering::SeqCst) {
                return;
            }
            // A writer raced with us: back off cleanly and retry.
            self.readers[hart].val.store(0, Ordering::Release);
            while self.writer_active.load(Ordering::Acquire) {
                crate::service_tlb_pending(hart);
                core::hint::spin_loop();
            }
        }
    }

    #[inline]
    pub fn read_unlock(&self, hart: usize) {
        debug_assert!(hart < MAX_HARTS);
        self.readers[hart].val.store(0, Ordering::Release);
    }

    #[inline]
    pub fn write_lock(&self, hart: usize) {
        self.writer_lock.acquire(hart);
        self.writer_active.store(true, Ordering::SeqCst);
        for h in 0..MAX_HARTS {
            if h == hart {
                continue;
            }
            while self.readers[h].val.load(Ordering::Acquire) != 0 {
                crate::service_tlb_pending(hart);
                core::hint::spin_loop();
            }
        }
    }

    #[inline]
    pub fn write_unlock(&self) {
        self.writer_active.store(false, Ordering::Release);
        self.writer_lock.release();
    }
}
