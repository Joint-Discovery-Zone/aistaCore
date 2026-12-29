//! Real U-mode VirtIO-MMIO v2 Block Device Driver using DMA + delegated PLIC IRQ.
//!
//! Capabilities granted by `init`:
//!   - slot 0: PLIC IRQ notification capability for the discovered VirtIO-BLK slot
//!   - Virtual address `MMIO_VA` (`0x3000_0000`): mapped VirtIO-MMIO v2 page
//!   - Virtual address `DMA_VA`  (`0x3100_0000`): mapped 4 KiB pinned DMA frame
//!   - `arg`: physical DMA bus address of the 4 KiB frame (obtained by `init`
//!     via `SYS_FRAME_DMA_ADDR`)
//!
//! Performs full VirtIO v2 negotiation, programs a real 3-descriptor virtqueue
//! in DMA memory, writes a 512-byte sector via DMA, sleeps on delegated PLIC
//! interrupt, reads the sector back into a disjoint DMA buffer, sleeps on PLIC
//! interrupt, and verifies byte-for-byte integrity. Zero VirtIO code in S-mode!
#![no_std]
#![no_main]

#[path = "../user_common.rs"]
mod common;

use aista_abi::*;
use common::{exit, log, log_dec, syscall};
use core::arch::asm;
use core::panic::PanicInfo;
use core::ptr::{read_volatile, write_volatile};

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    log("virtio_blk_driver: panic\n");
    exit(99)
}

const MMIO_WINDOW_VA: usize = 0x3000_0000;
const DMA_VA: usize = 0x3100_0000;
const VIRTIO_SLOTS: usize = 8;

// VirtIO-MMIO v2 register offsets
const REG_MAGIC: usize = 0x000;
const REG_VERSION: usize = 0x004;
const REG_DEVICE_ID: usize = 0x008;
const REG_DEVICE_FEATURES: usize = 0x010;
const REG_DEVICE_FEATURES_SEL: usize = 0x014;
const REG_DRIVER_FEATURES: usize = 0x020;
const REG_DRIVER_FEATURES_SEL: usize = 0x024;
const REG_QUEUE_SEL: usize = 0x030;
const REG_QUEUE_NUM_MAX: usize = 0x034;
const REG_QUEUE_NUM: usize = 0x038;
const REG_QUEUE_READY: usize = 0x044;
const REG_QUEUE_NOTIFY: usize = 0x050;
const REG_INTERRUPT_STATUS: usize = 0x060;
const REG_INTERRUPT_ACK: usize = 0x064;
const REG_STATUS: usize = 0x070;
const REG_QUEUE_DESC_LOW: usize = 0x080;
const REG_QUEUE_DESC_HIGH: usize = 0x084;
const REG_QUEUE_DRIVER_LOW: usize = 0x090;
const REG_QUEUE_DRIVER_HIGH: usize = 0x094;
const REG_QUEUE_DEVICE_LOW: usize = 0x0a0;
const REG_QUEUE_DEVICE_HIGH: usize = 0x0a4;

const STATUS_ACK: u32 = 1;
const STATUS_DRIVER: u32 = 2;
const STATUS_DRIVER_OK: u32 = 4;
const STATUS_FEATURES_OK: u32 = 8;

const VIRTQ_DESC_F_NEXT: u16 = 1;
const VIRTQ_DESC_F_WRITE: u16 = 2;
const VIRTIO_BLK_T_IN: u32 = 0;
const VIRTIO_BLK_T_OUT: u32 = 1;
const QUEUE_SIZE: usize = 8;

// Layout within the single 4 KiB DMA frame:
const OFF_DESC: usize = 0x000; // 8 * 16 = 128 bytes
const OFF_AVAIL: usize = 0x100; // flags(2) + idx(2) + ring[8](16) = 20 bytes
const OFF_USED: usize = 0x200; // flags(2) + idx(2) + ring[8](64) = 68 bytes
const OFF_REQ_HDR: usize = 0x300; // 16 bytes
const OFF_STATUS: usize = 0x320; // 1 byte
const OFF_TX_BUF: usize = 0x400; // 512 bytes
const OFF_RX_BUF: usize = 0x600; // 512 bytes

#[repr(C)]
struct VirtqDesc {
    addr: u64,
    len: u32,
    flags: u16,
    next: u16,
}

#[repr(C)]
struct VirtqAvail {
    flags: u16,
    idx: u16,
    ring: [u16; QUEUE_SIZE],
}

#[repr(C)]
struct VirtqUsedElem {
    id: u32,
    len: u32,
}

#[repr(C)]
struct VirtqUsed {
    flags: u16,
    idx: u16,
    ring: [VirtqUsedElem; QUEUE_SIZE],
}

#[repr(C)]
struct VirtioBlkReq {
    req_type: u32,
    reserved: u32,
    sector: u64,
}

#[inline]
fn rd32(base: usize, off: usize) -> u32 {
    unsafe { read_volatile((base + off) as *const u32) }
}
#[inline]
fn wr32(base: usize, off: usize, val: u32) {
    unsafe { write_volatile((base + off) as *mut u32, val) }
}
#[inline]
fn fence() {
    unsafe { asm!("fence rw, rw", options(nostack)) }
}

fn wait_irq_and_ack(base: usize, irq_slot: usize) {
    let mut word = 0u64;
    let rc = syscall(
        SYS_NOTIFY_WAIT,
        irq_slot,
        &mut word as *mut u64 as usize,
        u64::MAX as usize,
        0,
    );
    if rc != 0 || word == 0 {
        log("virtio_blk_driver: notify wait failed rc=");
        log_dec(rc as usize);
        log("\n");
        exit(20);
    }
    let isr = rd32(base, REG_INTERRUPT_STATUS);
    if isr != 0 {
        wr32(base, REG_INTERRUPT_ACK, isr);
    }
    if syscall(SYS_NOTIFY_ACK, irq_slot, 0, 0, 0) != 0 {
        exit(21);
    }
}

fn submit_blk_io(
    base: usize,
    irq_slot: usize,
    dma_pa: u64,
    req_type: u32,
    sector: u64,
    buf_off: usize,
    write_to_buf: bool,
    avail_seq: &mut u16,
) {
    unsafe {
        let hdr = (DMA_VA + OFF_REQ_HDR) as *mut VirtioBlkReq;
        write_volatile(&mut (*hdr).req_type, req_type);
        write_volatile(&mut (*hdr).reserved, 0);
        write_volatile(&mut (*hdr).sector, sector);
        write_volatile((DMA_VA + OFF_STATUS) as *mut u8, 0xff);

        let descs = (DMA_VA + OFF_DESC) as *mut VirtqDesc;
        write_volatile(
            descs.add(0),
            VirtqDesc {
                addr: dma_pa + OFF_REQ_HDR as u64,
                len: 16,
                flags: VIRTQ_DESC_F_NEXT,
                next: 1,
            },
        );
        write_volatile(
            descs.add(1),
            VirtqDesc {
                addr: dma_pa + buf_off as u64,
                len: 512,
                flags: VIRTQ_DESC_F_NEXT | if write_to_buf { VIRTQ_DESC_F_WRITE } else { 0 },
                next: 2,
            },
        );
        write_volatile(
            descs.add(2),
            VirtqDesc {
                addr: dma_pa + OFF_STATUS as u64,
                len: 1,
                flags: VIRTQ_DESC_F_WRITE,
                next: 0,
            },
        );

        let avail = (DMA_VA + OFF_AVAIL) as *mut VirtqAvail;
        let slot = (*avail_seq as usize) % QUEUE_SIZE;
        write_volatile(&mut (*avail).ring[slot], 0);
        fence();
        *avail_seq = avail_seq.wrapping_add(1);
        write_volatile(&mut (*avail).idx, *avail_seq);
        fence();
    }
    wr32(base, REG_QUEUE_NOTIFY, 0);

    let used = (DMA_VA + OFF_USED) as *const VirtqUsed;
    loop {
        fence();
        let u_idx = unsafe { read_volatile(&(*used).idx) };
        if u_idx == *avail_seq {
            let isr = rd32(base, REG_INTERRUPT_STATUS);
            if isr != 0 {
                wr32(base, REG_INTERRUPT_ACK, isr);
            }
            break;
        }
        wait_irq_and_ack(base, irq_slot);
    }
    fence();
    let status = unsafe { read_volatile((DMA_VA + OFF_STATUS) as *const u8) };
    if status != 0 {
        log("virtio_blk_driver: bad io status=");
        log_dec(status as usize);
        log("\n");
        exit(25);
    }
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn service_main(dma_pa: usize) -> ! {
    if dma_pa == 0 || (dma_pa & 0xfff) != 0 {
        exit(10);
    }
    // Probe all 8 VirtIO-MMIO slots mapped at 0x3000_0000..0x3000_8000 for DeviceID == 2 (block).
    let mut found: Option<(usize, usize)> = None;
    for k in 0..VIRTIO_SLOTS {
        let base = MMIO_WINDOW_VA + k * 0x1000;
        let magic = rd32(base, REG_MAGIC);
        let version = rd32(base, REG_VERSION);
        let dev_id = rd32(base, REG_DEVICE_ID);
        if magic == 0x7472_6976 && version == 2 && dev_id == 2 {
            // QEMU virt assigns PLIC IRQ (1 + k) to MMIO slot k; init grants IRQ (1+k) at cap slot (1+k).
            found = Some((base, 1 + k));
            break;
        }
    }
    let Some((base, irq_slot)) = found else {
        log("virtio_blk_driver: no virtio-blk v2 device found\n");
        exit(11);
    };

    // Standard VirtIO 1.2 device initialization sequence.
    wr32(base, REG_STATUS, 0);
    wr32(base, REG_STATUS, STATUS_ACK);
    wr32(base, REG_STATUS, STATUS_ACK | STATUS_DRIVER);

    // Accept VIRTIO_F_VERSION_1 (bit 32 -> word 1 bit 0).
    wr32(base, REG_DEVICE_FEATURES_SEL, 0);
    let _f0 = rd32(base, REG_DEVICE_FEATURES);
    wr32(base, REG_DEVICE_FEATURES_SEL, 1);
    let f1 = rd32(base, REG_DEVICE_FEATURES);
    wr32(base, REG_DRIVER_FEATURES_SEL, 0);
    wr32(base, REG_DRIVER_FEATURES, 0);
    wr32(base, REG_DRIVER_FEATURES_SEL, 1);
    wr32(base, REG_DRIVER_FEATURES, f1 & 1);

    wr32(
        base,
        REG_STATUS,
        STATUS_ACK | STATUS_DRIVER | STATUS_FEATURES_OK,
    );
    if rd32(base, REG_STATUS) & STATUS_FEATURES_OK == 0 {
        exit(12);
    }

    // Configure virtqueue 0 using DMA physical addresses.
    wr32(base, REG_QUEUE_SEL, 0);
    let qmax = rd32(base, REG_QUEUE_NUM_MAX);
    if (qmax as usize) < QUEUE_SIZE {
        exit(13);
    }
    wr32(base, REG_QUEUE_NUM, QUEUE_SIZE as u32);
    let desc_pa = dma_pa as u64 + OFF_DESC as u64;
    let avail_pa = dma_pa as u64 + OFF_AVAIL as u64;
    let used_pa = dma_pa as u64 + OFF_USED as u64;
    wr32(base, REG_QUEUE_DESC_LOW, desc_pa as u32);
    wr32(base, REG_QUEUE_DESC_HIGH, (desc_pa >> 32) as u32);
    wr32(base, REG_QUEUE_DRIVER_LOW, avail_pa as u32);
    wr32(base, REG_QUEUE_DRIVER_HIGH, (avail_pa >> 32) as u32);
    wr32(base, REG_QUEUE_DEVICE_LOW, used_pa as u32);
    wr32(base, REG_QUEUE_DEVICE_HIGH, (used_pa >> 32) as u32);
    wr32(base, REG_QUEUE_READY, 1);

    wr32(
        base,
        REG_STATUS,
        STATUS_ACK | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_DRIVER_OK,
    );

    // Fill 512-byte TX sector buffer with deterministic pattern; clear RX buffer.
    for i in 0..512usize {
        let b = ((i as u8).wrapping_mul(13)).wrapping_add(0x3a);
        unsafe {
            write_volatile((DMA_VA + OFF_TX_BUF + i) as *mut u8, b);
            write_volatile((DMA_VA + OFF_RX_BUF + i) as *mut u8, 0);
        }
    }

    let mut avail_seq = 0u16;
    // 1. DMA write sector 0 to QEMU virtual disk.
    submit_blk_io(
        base,
        irq_slot,
        dma_pa as u64,
        VIRTIO_BLK_T_OUT,
        0,
        OFF_TX_BUF,
        false,
        &mut avail_seq,
    );
    // 2. DMA readback sector 0 into separate RX buffer.
    submit_blk_io(
        base,
        irq_slot,
        dma_pa as u64,
        VIRTIO_BLK_T_IN,
        0,
        OFF_RX_BUF,
        true,
        &mut avail_seq,
    );

    // 3. Verify all 512 bytes match byte-for-byte.
    for i in 0..512usize {
        let expected = ((i as u8).wrapping_mul(13)).wrapping_add(0x3a);
        let got = unsafe { read_volatile((DMA_VA + OFF_RX_BUF + i) as *const u8) };
        if got != expected {
            log("virtio_blk_driver: sector data mismatch\n");
            exit(30);
        }
    }

    // Quiesce device before exit.
    wr32(base, REG_STATUS, 0);
    log("aista: user-virtio-blk-dma-ok\n");
    exit(0)
}
