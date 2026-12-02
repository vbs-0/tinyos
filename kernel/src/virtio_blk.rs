//! Legacy virtio-pci block driver.
//!
//! QEMU q35 has no virtio-mmio, so this uses legacy virtio-pci: a PCI scan finds
//! vendor 0x1AF4 / device 0x1001, BAR0 is an I/O BAR, and the legacy registers drive a
//! queue in a page-aligned static buffer. The queue uses the device's reported size.

use core::arch::asm;

use crate::pci::PciDevice;
use crate::serial;

const HOST_FEATURES: u16 = 0x00;
const GUEST_FEATURES: u16 = 0x04;
const QUEUE_PFN: u16 = 0x08;
const QUEUE_SIZE: u16 = 0x0C;
const QUEUE_SELECT: u16 = 0x0E;
const QUEUE_NOTIFY: u16 = 0x10;
const STATUS: u16 = 0x12;

const QUEUE_ENTRIES: usize = 8;
const DESC_SIZE: usize = 16;
const QUEUE_BYTES: usize = 16384;
const SECTOR_BYTES: usize = 512;

const VIRTQ_DESC_F_NEXT: u16 = 1;
const VIRTQ_DESC_F_WRITE: u16 = 2;

#[repr(align(4096))]
struct AlignedQueue([u8; QUEUE_BYTES]);

static mut QUEUE: AlignedQueue = AlignedQueue([0; QUEUE_BYTES]);

static mut QUEUE_SIZE_ACTUAL: usize = 0;
static mut AVAIL_OFFSET: usize = 0;
static mut USED_OFFSET: usize = 0;
static mut AVAIL_IDX: u16 = 0;
static mut USED_IDX: u16 = 0;
static mut BAR: u16 = 0;

fn align_up(value: usize, alignment: usize) -> usize {
    (value + alignment - 1) & !(alignment - 1)
}

fn outb(port: u16, value: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
    }
}

fn inb(port: u16) -> u8 {
    let value: u8;
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags));
    }
    value
}

fn outw(port: u16, value: u16) {
    unsafe {
        asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags));
    }
}

fn inw(port: u16) -> u16 {
    let value: u16;
    unsafe {
        asm!("in ax, dx", in("dx") port, out("ax") value, options(nomem, nostack, preserves_flags));
    }
    value
}

fn outl(port: u16, value: u32) {
    unsafe {
        asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack, preserves_flags));
    }
}

fn inl(port: u16) -> u32 {
    let value: u32;
    unsafe {
        asm!("in eax, dx", in("dx") port, out("eax") value, options(nomem, nostack, preserves_flags));
    }
    value
}

unsafe fn write_desc(index: usize, addr: u64, len: u32, flags: u16, next: u16) {
    let base = QUEUE.0.as_mut_ptr();
    let desc = base.add(index * DESC_SIZE);
    core::ptr::write_volatile(desc as *mut u64, addr);
    core::ptr::write_volatile(desc.add(8) as *mut u32, len);
    core::ptr::write_volatile(desc.add(12) as *mut u16, flags);
    core::ptr::write_volatile(desc.add(14) as *mut u16, next);
}

unsafe fn queue_init(verbose: bool) -> bool {
    outb(BAR + STATUS, 0); // reset
    let mut spins = 0u32;
    while inb(BAR + STATUS) != 0 && spins < 1_000_000 {
        spins += 1;
    }
    outb(BAR + STATUS, 1); // ACK
    outb(BAR + STATUS, 3); // ACK | DRIVER

    let _host = inl(BAR + HOST_FEATURES);
    outl(BAR + GUEST_FEATURES, 0);

    outw(BAR + QUEUE_SELECT, 0);
    let size = inw(BAR + QUEUE_SIZE);
    if size < QUEUE_ENTRIES as u16 {
        serial::write_str("virtio-blk: queue too small\n");
        return false;
    }

    QUEUE_SIZE_ACTUAL = size as usize;
    AVAIL_OFFSET = DESC_SIZE * QUEUE_SIZE_ACTUAL;
    USED_OFFSET = align_up(AVAIL_OFFSET + 6 + 2 * QUEUE_SIZE_ACTUAL, 4096);
    if USED_OFFSET + 6 + 8 * QUEUE_SIZE_ACTUAL > QUEUE_BYTES {
        serial::write_str("virtio-blk: queue buffer too small\n");
        return false;
    }

    // Reset does not clear ring memory; stale used indices would fake a completion.
    core::ptr::write_bytes(
        QUEUE.0.as_mut_ptr().add(AVAIL_OFFSET),
        0,
        6 + 2 * QUEUE_SIZE_ACTUAL,
    );
    core::ptr::write_bytes(
        QUEUE.0.as_mut_ptr().add(USED_OFFSET),
        0,
        6 + 8 * QUEUE_SIZE_ACTUAL,
    );

    let base = QUEUE.0.as_mut_ptr() as u64;
    outl(BAR + QUEUE_PFN, (base >> 12) as u32);
    outb(BAR + STATUS, 7); // ACK | DRIVER | DRIVER_OK
    AVAIL_IDX = 0;
    USED_IDX = 0;
    if verbose {
        serial::write_str("virtio-blk: queue ready, size=");
        serial::write_dec(size as u64);
        serial::write_str(" avail@");
        serial::write_dec(AVAIL_OFFSET as u64);
        serial::write_str(" used@");
        serial::write_dec(USED_OFFSET as u64);
        serial::write_str("\n");
    }
    true
}

pub unsafe fn init(device: &PciDevice) -> bool {
    BAR = device.bar0;
    AVAIL_IDX = 0;
    USED_IDX = 0;
    serial::write_str("virtio-blk: pci ");
    serial::write_dec(device.device as u64);
    serial::write_str(" bar0=");
    serial::write_hex(BAR as u64);
    serial::write_str("\n");
    queue_init(true)
}

/// Writes one 512-byte sector (virtio request type 1).
pub unsafe fn write_sectors(sector: u64, data: *const u8, count: u64) -> bool {
    let mut request = [0u8; 16];
    request[0..4].copy_from_slice(&1u32.to_le_bytes());
    request[8..16].copy_from_slice(&sector.to_le_bytes());
    let mut status: u8 = 0xFF;
    write_desc(0, request.as_ptr() as u64, 16, VIRTQ_DESC_F_NEXT, 1);
    write_desc(1, data as u64, (count * SECTOR_BYTES as u64) as u32, VIRTQ_DESC_F_NEXT, 2);
    write_desc(2, &mut status as *mut u8 as u64, 1, VIRTQ_DESC_F_WRITE, 0);
    let avail = QUEUE.0.as_mut_ptr().add(AVAIL_OFFSET);
    let size = QUEUE_SIZE_ACTUAL as u16;
    let slot = (AVAIL_IDX % size) as usize;
    core::ptr::write_volatile(avail.add(4 + slot * 2) as *mut u16, 0);
    AVAIL_IDX = AVAIL_IDX.wrapping_add(1);
    core::ptr::write_volatile(avail.add(2) as *mut u16, AVAIL_IDX);
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    outw(BAR + QUEUE_NOTIFY, 0);
    let used = QUEUE.0.as_mut_ptr().add(USED_OFFSET);
    let mut spins = 0u64;
    loop {
        let used_idx = core::ptr::read_volatile(used.add(2) as *const u16);
        if used_idx >= AVAIL_IDX {
            USED_IDX = used_idx;
            break;
        }
        spins += 1;
        if spins > 50_000_000 {
            return false;
        }
    }
    status == 0
}

pub unsafe fn write_sector(sector: u64, data: *const u8) -> bool {
    let mut request = [0u8; 16];
    request[0..4].copy_from_slice(&1u32.to_le_bytes());
    request[8..16].copy_from_slice(&sector.to_le_bytes());
    let mut status: u8 = 0xFF;
    write_desc(0, request.as_ptr() as u64, 16, VIRTQ_DESC_F_NEXT, 1);
    write_desc(1, data as u64, SECTOR_BYTES as u32, VIRTQ_DESC_F_NEXT, 2);
    write_desc(2, &mut status as *mut u8 as u64, 1, VIRTQ_DESC_F_WRITE, 0);

    let avail = QUEUE.0.as_mut_ptr().add(AVAIL_OFFSET);
    let size = QUEUE_SIZE_ACTUAL as u16;
    let slot = (AVAIL_IDX % size) as usize;
    core::ptr::write_volatile(avail.add(4 + slot * 2) as *mut u16, 0);
    AVAIL_IDX = AVAIL_IDX.wrapping_add(1);
    core::ptr::write_volatile(avail.add(2) as *mut u16, AVAIL_IDX);
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    outw(BAR + QUEUE_NOTIFY, 0);

    let used = QUEUE.0.as_mut_ptr().add(USED_OFFSET);
    let mut spins = 0u64;
    loop {
        let used_idx = core::ptr::read_volatile(used.add(2) as *const u16);
        if used_idx >= AVAIL_IDX {
            USED_IDX = used_idx;
            break;
        }
        spins += 1;
        if spins > 50_000_000 {
            return false;
        }
    }
    status == 0
}

pub unsafe fn read_sector(sector: u64, out: *mut u8) -> bool {
    // Stack buffers: their addresses escape into volatile descriptors, so the compiler
    // cannot fold the stores away, and the device can DMA into them.
    let mut request = [0u8; 16];
    request[8..16].copy_from_slice(&sector.to_le_bytes());
    let mut data = [0u8; SECTOR_BYTES];
    let mut status: u8 = 0xFF;

    write_desc(0, request.as_ptr() as u64, 16, VIRTQ_DESC_F_NEXT, 1);
    write_desc(
        1,
        data.as_mut_ptr() as u64,
        SECTOR_BYTES as u32,
        VIRTQ_DESC_F_NEXT | VIRTQ_DESC_F_WRITE,
        2,
    );
    write_desc(2, &mut status as *mut u8 as u64, 1, VIRTQ_DESC_F_WRITE, 0);

    let avail = QUEUE.0.as_mut_ptr().add(AVAIL_OFFSET);
    let size = QUEUE_SIZE_ACTUAL as u16;
    let slot = (AVAIL_IDX % size) as usize;
    core::ptr::write_volatile(avail.add(4 + slot * 2) as *mut u16, 0);
    AVAIL_IDX = AVAIL_IDX.wrapping_add(1);
    core::ptr::write_volatile(avail.add(2) as *mut u16, AVAIL_IDX);

    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    outw(BAR + QUEUE_NOTIFY, 0);

    let used = QUEUE.0.as_mut_ptr().add(USED_OFFSET);
    let mut spins = 0u64;
    loop {
        let used_idx = core::ptr::read_volatile(used.add(2) as *const u16);
        if used_idx >= AVAIL_IDX {
            USED_IDX = used_idx;
            break;
        }
        spins += 1;
        if spins > 50_000_000 {
            serial::write_str("virtio-blk: timeout\n");
            return false;
        }
    }

    if status != 0 {
        serial::write_str("virtio-blk: status=");
        serial::write_dec(status as u64);
        serial::write_str(" used=");
        serial::write_dec(USED_IDX as u64);
        serial::write_str("\n");
        return false;
    }

    core::ptr::copy_nonoverlapping(data.as_ptr(), out, SECTOR_BYTES);
    true
}
/// Reads block 0 and prints it; used by the M1 verification path.
pub unsafe fn read_block0(device: &PciDevice) {
    if !init(device) {
        return;
    }
    let mut buffer = [0u8; SECTOR_BYTES];
    if !read_sector(0, buffer.as_mut_ptr()) {
        return;
    }
    serial::write_str("virtio-blk: block 0:");
    let mut i = 0;
    while i < 16 {
        serial::write_str(" ");
        serial::write_hex(buffer[i] as u64);
        i += 1;
    }
    serial::write_str("\nvirtio-blk: ascii: ");
    let mut j = 0;
    while j < 16 {
        let byte = buffer[j];
        let printable = if byte >= 0x20 && byte < 0x7F { byte } else { b'.' };
        serial::write_byte(printable);
        j += 1;
    }
    serial::write_str("\n");
}

