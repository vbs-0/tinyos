//! Legacy virtio-pci block driver: reads block 0 and prints it.
//!
//! Legacy layout is used because q35 + OVMF has no virtio-mmio transport and legacy PCI
//! avoids modern capability parsing. The queue lives in a page-aligned static buffer.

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

static mut QUEUE_SIZE_ACTUAL: usize = 0;
static mut AVAIL_OFFSET: usize = 0;
static mut USED_OFFSET: usize = 0;

fn align_up(value: usize, alignment: usize) -> usize {
    (value + alignment - 1) & !(alignment - 1)
}

const VIRTQ_DESC_F_NEXT: u16 = 1;
const VIRTQ_DESC_F_WRITE: u16 = 2;

#[repr(align(4096))]
struct AlignedQueue([u8; QUEUE_BYTES]);

static mut QUEUE: AlignedQueue = AlignedQueue([0; QUEUE_BYTES]);
static mut REQUEST: [u8; 16] = [0; 16];
static mut DATA: [u8; 512] = [0; 512];
static mut STATUS_BYTE: [u8; 1] = [0xFF];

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

unsafe fn queue_init(bar: u16) -> bool {
    outb(bar + STATUS, 0); // reset
    let mut spins = 0u32;
    while inb(bar + STATUS) != 0 && spins < 1_000_000 {
        spins += 1;
    }
    outb(bar + STATUS, 1); // ACK
    outb(bar + STATUS, 3); // ACK | DRIVER

    let _host = inl(bar + HOST_FEATURES);
    outl(bar + GUEST_FEATURES, 0);

    outw(bar + QUEUE_SELECT, 0);
    let size = inw(bar + QUEUE_SIZE);
    if size < QUEUE_ENTRIES as u16 {
        serial::write_str("virtio-blk: queue too small\n");
        return false;
    }

    // Legacy layout uses the device's queue size for the descriptor table.
    QUEUE_SIZE_ACTUAL = size as usize;
    AVAIL_OFFSET = DESC_SIZE * QUEUE_SIZE_ACTUAL;
    USED_OFFSET = align_up(AVAIL_OFFSET + 6 + 2 * QUEUE_SIZE_ACTUAL, 4096);
    if USED_OFFSET + 6 + 8 * QUEUE_SIZE_ACTUAL > QUEUE_BYTES {
        serial::write_str("virtio-blk: queue buffer too small\n");
        return false;
    }

    let base = QUEUE.0.as_mut_ptr() as u64;
    outl(bar + QUEUE_PFN, (base >> 12) as u32);
    outb(bar + STATUS, 7); // ACK | DRIVER | DRIVER_OK
    serial::write_str("virtio-blk: queue ready, size=");
    serial::write_dec(size as u64);
    serial::write_str(" avail@");
    serial::write_dec(AVAIL_OFFSET as u64);
    serial::write_str(" used@");
    serial::write_dec(USED_OFFSET as u64);
    serial::write_str("\n");
    true
}

pub unsafe fn read_block0(device: &PciDevice) {
    let bar = device.bar0;
    serial::write_str("virtio-blk: pci ");
    serial::write_dec(device.device as u64);
    serial::write_str(" bar0=");
    serial::write_hex(bar as u64);
    serial::write_str("\n");

    if !queue_init(bar) {
        return;
    }

    // Request header: type 0 (read), reserved 0, sector 0.
    REQUEST[0] = 0;
    REQUEST[1] = 0;
    REQUEST[2] = 0;
    REQUEST[3] = 0;
    let mut index = 4;
    while index < 16 {
        REQUEST[index] = 0;
        index += 1;
    }
    STATUS_BYTE[0] = 0xFF;

    write_desc(
        0,
        REQUEST.as_ptr() as u64,
        16,
        VIRTQ_DESC_F_NEXT,
        1,
    );
    write_desc(
        1,
        DATA.as_ptr() as u64,
        512,
        VIRTQ_DESC_F_NEXT | VIRTQ_DESC_F_WRITE,
        2,
    );
    write_desc(2, STATUS_BYTE.as_ptr() as u64, 1, VIRTQ_DESC_F_WRITE, 0);

    // Avail ring: fill ring[0] with head 0, then publish idx = 1.
    let avail = QUEUE.0.as_mut_ptr().add(AVAIL_OFFSET);
    core::ptr::write_volatile(avail as *mut u16, 0); // flags
    core::ptr::write_volatile(avail.add(4) as *mut u16, 0); // ring[0] = head 0
    core::ptr::write_volatile(avail.add(2) as *mut u16, 1); // idx = 1

    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    outw(bar + QUEUE_NOTIFY, 0);

    // Wait for the used ring to advance to 1.
    let used = QUEUE.0.as_mut_ptr().add(USED_OFFSET);
    let mut spins = 0u64;
    loop {
        let used_idx = core::ptr::read_volatile(used.add(2) as *const u16);
        if used_idx >= 1 {
            break;
        }
        spins += 1;
        if spins > 200_000_000 {
            serial::write_str("virtio-blk: timeout\n");
            serial::write_str("virtio-blk: used flags=");
            serial::write_dec(core::ptr::read_volatile(used as *const u16) as u64);
            serial::write_str(" idx=");
            serial::write_dec(core::ptr::read_volatile(used.add(2) as *const u16) as u64);
            serial::write_str(" ring0.id=");
            serial::write_dec(core::ptr::read_volatile(used.add(4) as *const u32) as u64);
            serial::write_str(" ring0.len=");
            serial::write_dec(core::ptr::read_volatile(used.add(8) as *const u32) as u64);
            serial::write_str(" avail.idx=");
            serial::write_dec(core::ptr::read_volatile(avail.add(2) as *const u16) as u64);
            serial::write_str(" status=");
            serial::write_dec(inb(bar + STATUS) as u64);
            serial::write_str("\n");
            return;
        }
    }

    if STATUS_BYTE[0] != 0 {
        serial::write_str("virtio-blk: request status=");
        serial::write_dec(STATUS_BYTE[0] as u64);
        serial::write_str("\n");
        return;
    }

    serial::write_str("virtio-blk: block 0:");
    let mut i = 0;
    while i < 16 {
        serial::write_str(" ");
        serial::write_hex(DATA[i] as u64);
        i += 1;
    }
    serial::write_str("\nvirtio-blk: ascii: ");
    let mut j = 0;
    while j < 16 {
        let byte = DATA[j];
        let printable = if byte >= 0x20 && byte < 0x7F { byte } else { b'.' };
        serial::write_byte(printable);
        j += 1;
    }
    serial::write_str("\n");
}
