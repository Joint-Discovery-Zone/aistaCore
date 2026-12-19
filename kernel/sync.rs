//! SMP synchronization primitives and lock ordering.
//!
//! Lock order: `KERNEL_LOCK` -> `CONSOLE_LOCK`. The console lock is never held
//! while acquiring `KERNEL_LOCK`; user console output copies its buffer under
//! `KERNEL_LOCK`, releases it, then takes `CONSOLE_LOCK` for the actual write.
use core::sync::atomic::{AtomicUsize, Ordering};

/// FIFO ticket spinlock. Waiters take tickets in arrival order, avoiding the
/// barging/starvation behavior of a simple test-and-set spinlock.
pub struct SpinLock {
    next: AtomicUsize,
    owner: AtomicUsize,
}

impl SpinLock {
    pub const fn new() -> Self {
        Self {
            next: AtomicUsize::new(0),
            owner: AtomicUsize::new(0),
        }
    }

    #[inline]
    pub fn acquire(&self) {
        let ticket = self.next.fetch_add(1, Ordering::Relaxed);
        while self.owner.load(Ordering::Acquire) != ticket {
            core::hint::spin_loop();
        }
    }

    #[inline]
    pub fn release(&self) {
        self.owner.fetch_add(1, Ordering::Release);
    }
}
