//! Modern virtio-pci keyboard driver (virtio-keyboard-pci, device 0x1052).
//!
//! Parses the PCI capability list to find the common/notify config structures, programs
//! queue 0 (eventq), and polls completed events. Key presses are translated to ASCII and
//! pushed into the keyboard ring buffer.

use core::arch::asm;

use crate::keyboard;
use crate::pci;
use crate::serial;

const BUFFERS: usize = 16;
const DESC_SIZE: usize = 16;
const QUEUE_BYTES: usize = 16384;

#[repr(align(4096))]
struct AlignedQueue([u8; QUEUE_BYTES]);

static mut QUEUE: AlignedQueue = AlignedQueue([0; QUEUE_BYTES]);
static mut EVENTS: [[u8; 8]; BUFFERS] = [[0; 8]; BUFFERS];
static mut QUEUE_SIZE_ACTUAL: usize = 0;
static mut AVAIL_OFFSET: usize = 0;
static mut USED_OFFSET: usize = 0;
static mut AVAIL_IDX: u16 = 0;
static mut USED_IDX: u16 = 0;
static mut READY: bool = false;

static mut COMMON: u64 = 0;
static mut NOTIFY: u64 = 0;
static mut NOTIFY_MULT: u32 = 0;

fn align_up(value: usize, alignment: usize) -> usize {
    (value + alignment - 1) & !(alignment - 1)
}

unsafe fn mmio_read8(addr: u64) -> u8 {
    core::ptr::read_volatile(addr as *const u8)
}
unsafe fn mmio_read16(addr: u64) -> u16 {
    core::ptr::read_volatile(addr as *const u16)
}
unsafe fn mmio_read32(addr: u64) -> u32 {
    core::ptr::read_volatile(addr as *const u32)
}
unsafe fn mmio_write8(addr: u64, value: u8) {
    core::ptr::write_volatile(addr as *mut u8, value)
}
unsafe fn mmio_write16(addr: u64, value: u16) {
    core::ptr::write_volatile(addr as *mut u16, value)
}
unsafe fn mmio_write32(addr: u64, value: u32) {
    core::ptr::write_volatile(addr as *mut u32, value)
}
unsafe fn mmio_write64(addr: u64, value: u64) {
    core::ptr::write_volatile(addr as *mut u64, value)
}

unsafe fn write_desc(index: usize, addr: u64, len: u32, flags: u16) {
    let desc = QUEUE.0.as_mut_ptr().add(index * DESC_SIZE);
    core::ptr::write_volatile(desc as *mut u64, addr);
    core::ptr::write_volatile(desc.add(8) as *mut u32, len);
    core::ptr::write_volatile(desc.add(12) as *mut u16, flags);
    core::ptr::write_volatile(desc.add(14) as *mut u16, 0);
}

static mut SHIFT: bool = false;
static mut CTRL: bool = false;

fn translate(code: u16, shift: bool) -> u8 {
    let (plain, shifted) = match code {
        16 => (b'q', b'Q'), 17 => (b'w', b'W'), 18 => (b'e', b'E'), 19 => (b'r', b'R'),
        20 => (b't', b'T'), 21 => (b'y', b'Y'), 22 => (b'u', b'U'), 23 => (b'i', b'I'),
        24 => (b'o', b'O'), 25 => (b'p', b'P'), 30 => (b'a', b'A'), 31 => (b's', b'S'),
        32 => (b'd', b'D'), 33 => (b'f', b'F'), 34 => (b'g', b'G'), 35 => (b'h', b'H'),
        36 => (b'j', b'J'), 37 => (b'k', b'K'), 38 => (b'l', b'L'), 44 => (b'z', b'Z'),
        45 => (b'x', b'X'), 46 => (b'c', b'C'), 47 => (b'v', b'V'), 48 => (b'b', b'B'),
        49 => (b'n', b'N'), 50 => (b'm', b'M'),
        2 => (b'1', b'!'), 3 => (b'2', b'@'), 4 => (b'3', b'#'), 5 => (b'4', b'$'),
        6 => (b'5', b'%'), 7 => (b'6', b'^'), 8 => (b'7', b'&'), 9 => (b'8', b'*'),
        10 => (b'9', b'('), 11 => (b'0', b')'),
        12 => (b'-', b'_'), 13 => (b'=', b'+'), 26 => (b'[', b'{'), 27 => (b']', b'}'),
        39 => (b';', b':'), 40 => (b'\'', b'"'), 41 => (b'`', b'~'), 43 => (b'\\', b'|'),
        51 => (b',', b'<'), 52 => (b'.', b'>'), 53 => (b'/', b'?'),
        57 => (b' ', b' '), 28 => (b'\n', b'\n'), 14 => (0x08, 0x08), 15 => (b' ', b' '),
        103 => (0x81, 0x81), 108 => (0x82, 0x82), 105 => (0x83, 0x83), 106 => (0x84, 0x84),
        _ => (0, 0),
    };
    if shift { shifted } else { plain }
}
unsafe fn map_region(base: u64, len: u64) {
    let start = base & !0xFFF;
    let end = (base + len + 0xFFF) & !0xFFF;
    let mut addr = start;
    while addr < end {
        if addr >= 0x1_0000_0000 {
            crate::paging::map_high(addr, addr, true, false);
        } else {
            crate::paging::map_page(addr, addr, true, false);
        }
        addr += 4096;
    }
}

pub unsafe fn init(device: &pci::PciDevice) -> bool {
    let (bar, offset, _length) = match pci::find_capability(device.device, 1) {
        Some(cap) => cap,
        None => {
            serial::write_str("virtio-input: no common cap\n");
            return false;
        }
    };
    let common = match pci::bar_address(device.device, bar) {
        Some(base) => base + offset as u64,
        None => return false,
    };
    let (nbar, noffset, _) = match pci::find_capability(device.device, 2) {
        Some(cap) => cap,
        None => {
            serial::write_str("virtio-input: no notify cap\n");
            return false;
        }
    };
    let notify = match pci::bar_address(device.device, nbar) {
        Some(base) => base + noffset as u64,
        None => return false,
    };
    COMMON = common;
    NOTIFY = notify;
    map_region(common, 0x1000);
    map_region(notify, 0x1000);
    NOTIFY_MULT = pci::notify_multiplier(device.device);

    // Reset, ACK, DRIVER.
    mmio_write8(common + 20, 0);
    let mut spins = 0u32;
    while mmio_read8(common + 20) != 0 && spins < 1_000_000 {
        spins += 1;
    }
    mmio_write8(common + 20, 1);
    mmio_write8(common + 20, 3);

    // No optional features.
    mmio_write32(common + 0, 0);
    let _features_low = mmio_read32(common + 4);
    mmio_write32(common + 8, 0);
    mmio_write32(common + 12, 0);

    mmio_write8(common + 20, 3 | 8); // FEATURES_OK
    if mmio_read8(common + 20) & 8 == 0 {
        serial::write_str("virtio-input: features rejected\n");
        return false;
    }

    mmio_write16(common + 22, 0); // queue_select
    let size = mmio_read16(common + 24) as usize;
    if size < BUFFERS {
        serial::write_str("virtio-input: queue too small\n");
        return false;
    }
    QUEUE_SIZE_ACTUAL = size;
    AVAIL_OFFSET = DESC_SIZE * size;
    USED_OFFSET = align_up(AVAIL_OFFSET + 6 + 2 * size, 4096);
    if USED_OFFSET + 6 + 8 * size > QUEUE_BYTES {
        return false;
    }
    core::ptr::write_bytes(QUEUE.0.as_mut_ptr().add(AVAIL_OFFSET), 0, 6 + 2 * size);
    core::ptr::write_bytes(QUEUE.0.as_mut_ptr().add(USED_OFFSET), 0, 6 + 8 * size);

    let base = QUEUE.0.as_mut_ptr() as u64;
    mmio_write64(common + 32, base);
    mmio_write64(common + 40, base + AVAIL_OFFSET as u64);
    mmio_write64(common + 48, base + USED_OFFSET as u64);
    mmio_write16(common + 28, 1); // queue_enable
    mmio_write8(common + 20, 3 | 8 | 4); // DRIVER_OK

    let mut index = 0usize;
    while index < BUFFERS {
        write_desc(index, EVENTS[index].as_mut_ptr() as u64, 8, 2);
        index += 1;
    }
    let avail = QUEUE.0.as_mut_ptr().add(AVAIL_OFFSET);
    index = 0;
    while index < BUFFERS {
        core::ptr::write_volatile(avail.add(4 + index * 2) as *mut u16, index as u16);
        index += 1;
    }
    AVAIL_IDX = BUFFERS as u16;
    core::ptr::write_volatile(avail.add(2) as *mut u16, AVAIL_IDX);

    let notify_off = mmio_read16(common + 30) as u64;
    let notify_addr = NOTIFY + notify_off * NOTIFY_MULT as u64;
    mmio_write16(notify_addr, 0);

    READY = true;
    serial::write_str("virtio-input: modern ready\n");
    true
}

pub unsafe fn poll() {
    if !READY {
        return;
    }
    let used = QUEUE.0.as_mut_ptr().add(USED_OFFSET);
    let mut used_idx = core::ptr::read_volatile(used.add(2) as *const u16);
    while USED_IDX != used_idx {
        let slot = (USED_IDX as usize) % QUEUE_SIZE_ACTUAL;
        let entry = used.add(4 + slot * 8);
        let id = core::ptr::read_volatile(entry as *const u32) as usize;
        if id < BUFFERS {
            let event = &EVENTS[id];
            let event_type = u16::from_le_bytes([event[0], event[1]]);
            let code = u16::from_le_bytes([event[2], event[3]]);
            let value = u32::from_le_bytes([event[4], event[5], event[6], event[7]]);
            if event_type == 1 && (code == 42 || code == 54) {
                SHIFT = value != 0;
            } else if event_type == 1 && value != 0 {
                let character = translate(code, SHIFT);
                if character != 0 {
                    keyboard::push_byte(character);
                }
            }            let avail = QUEUE.0.as_mut_ptr().add(AVAIL_OFFSET);
            let avail_slot = (AVAIL_IDX as usize) % QUEUE_SIZE_ACTUAL;
            core::ptr::write_volatile(avail.add(4 + avail_slot * 2) as *mut u16, id as u16);
            AVAIL_IDX = AVAIL_IDX.wrapping_add(1);
            core::ptr::write_volatile(avail.add(2) as *mut u16, AVAIL_IDX);
            let notify_off = mmio_read16(COMMON + 30) as u64;
            let notify_addr = NOTIFY + notify_off * NOTIFY_MULT as u64;
            mmio_write16(notify_addr, 0);
        }
        USED_IDX = USED_IDX.wrapping_add(1);
        used_idx = core::ptr::read_volatile(used.add(2) as *const u16);
    }
}


