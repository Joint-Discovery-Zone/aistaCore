//! PLIC interrupt delegation to notification objects.
use super::*;
use core::ptr::{read_volatile, write_volatile};

// ---------------------------------------------------------------------------
// Notification and PLIC interrupt delegation.
// ---------------------------------------------------------------------------

pub(crate) const PLIC_BASE: usize = 0x0c00_0000;
pub(crate) const PLIC_PRIORITY: usize = PLIC_BASE;
pub(crate) const PLIC_ENABLE_BASE: usize = PLIC_BASE + 0x2000;
pub(crate) const PLIC_CONTEXT_BASE: usize = PLIC_BASE + 0x20_0000;
pub(crate) const PLIC_MAX_SOURCES: usize = 1023;

pub(crate) fn plic_read(addr: usize) -> u32 {
    unsafe { read_volatile(addr as *const u32) }
}
pub(crate) fn plic_write(addr: usize, value: u32) {
    unsafe { write_volatile(addr as *mut u32, value) };
}

/// Enable or disable one PLIC source on the S-mode context of every online
/// hart. Using all harts keeps delegated interrupts delivery-safe when a
/// driver task is migrated by the scheduler.
pub unsafe fn plic_set_enable_all(irq: usize, enable: bool) {
    if irq == 0 || irq > PLIC_MAX_SOURCES {
        return;
    }
    let mask = crate::ONLINE_MASK.load(core::sync::atomic::Ordering::Acquire);
    for h in 0..crate::MAX_HARTS {
        if mask & (1usize << h) == 0 {
            continue;
        }
        let ctx = 2 * h + 1;
        let addr = PLIC_ENABLE_BASE + ctx * 0x80 + (irq / 32) * 4;
        let mut bits = plic_read(addr);
        let bit = 1u32 << (irq % 32);
        if enable {
            bits |= bit;
        } else {
            bits &= !bit;
        }
        plic_write(addr, bits);
    }
}

pub unsafe fn handle_external_irq_locked(hart: usize) {
    let ctx = 2 * hart + 1;
    let claim_addr = PLIC_CONTEXT_BASE + ctx * 0x1000 + 4;
    let irq = plic_read(claim_addr) as usize;
    if irq == 0 {
        return;
    }
    let mut found = None;
    for i in 0..MAX_NOTIFICATIONS {
        let n = &*notification_ptr(i);
        if n.used && n.irq != NO_IRQ && n.irq as usize == irq {
            found = Some(i);
            break;
        }
    }
    plic_set_enable_all(irq, false);
    plic_write(claim_addr + 4, irq as u32); // complete
    if let Some(i) = found {
        notify_signal_locked(i, 1u64 << (irq & 63));
    } else {
        let mut line = LogLine::new();
        line.push(b"aista: unbound external irq=").push_dec(irq as u64).push(b"\n");
        line.emit();
    }
}

/// Trap entry clears `sstatus.SIE`, so an idle hart spinning in S-mode can never
/// take a delegated interrupt as a trap: a system whose tasks are all blocked
/// would park forever with the interrupt still pending. Claiming from the PLIC
/// is what the trap path does, and it returns 0 when nothing is pending, so the
/// idle loop can poll it directly.
pub unsafe fn poll_idle_external_irq_locked(hart: usize) {
    let claim_addr = PLIC_CONTEXT_BASE + (2 * hart + 1) * 0x1000 + 4;
    if plic_read(claim_addr) != 0 {
        handle_external_irq_locked(hart);
    }
}
