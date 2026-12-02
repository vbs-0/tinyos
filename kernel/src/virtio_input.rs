//! Legacy virtio-input keyboard driver (virtio-keyboard-pci).
//!
//! Event queue 0 receives 8-byte events: type u16, code u16, value u32. Key presses
//! (type 1, value 1) are translated from Linux key codes to ASCII and pushed into the
//! keyboard ring buffer. Polled from the `read` syscall; no interrupts required.

use core::arch::asm;

use crate::keyboard;
use crate::pci::PciDevice;
use crate::serial;

const HOST_FEATURES: u16 = 0x00;
const GUEST_FEATURES: u16 = 0x04;
const QUEUE_PFN: u16 = 0x08;
const QUEUE_SIZE: u16 = 0x0C;
const QUEUE_SELECT: u16 = 0x0E;
const QUEUE_NOTIFY: u16 = 0x10;
const STATUS: u16 = 0x12;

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
static mut BAR: u16 = 0;
static mut READY: bool = false;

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

fn align_up(value: usize, alignment: usize) -> usize {
    (value + alignment - 1) & !(alignment - 1)
}

unsafe fn write_desc(index: usize, addr: u64, len: u32, flags: u16) {
    let desc = QUEUE.0.as_mut_ptr().add(index * DESC_SIZE);
    core::ptr::write_volatile(desc as *mut u64, addr);
    core::ptr::write_volatile(desc.add(8) as *mut u32, len);
    core::ptr::write_volatile(desc.add(12) as *mut u16, flags);
    core::ptr::write_volatile(desc.add(14) as *mut u16, 0);
}

fn translate(code: u16) -> u8 {
    match code {
        16 => b'q', 17 => b'w', 18 => b'e', 19 => b'r', 20 => b't', 21 => b'y',
        22 => b'u', 23 => b'i', 24 => b'o', 25 => b'p',
        30 => b'a', 31 => b's', 32 => b'd', 33 => b'f', 34 => b'g', 35 => b'h',
        36 => b'j', 37 => b'k', 38 => b'l',
        44 => b'z', 45 => b'x', 46 => b'c', 47 => b'v', 48 => b'b', 49 => b'n', 50 => b'm',
        2 => b'1', 3 => b'2', 4 => b'3', 5 => b'4', 6 => b'5', 7 => b'6', 8 => b'7',
        9 => b'8', 10 => b'9', 11 => b'0',
        57 => b' ', 28 => b'\n', 14 => 0x08,
        _ => 0,
    }
}

pub unsafe fn init(device: &PciDevice) -> bool {
    BAR = device.bar0;
    outb(BAR + STATUS, 0);
    outb(BAR + STATUS, 1);
    outb(BAR + STATUS, 3);
    let _host = inl(BAR + HOST_FEATURES);
    outl(BAR + GUEST_FEATURES, 0);

    outw(BAR + QUEUE_SELECT, 0);
    let size = inw(BAR + QUEUE_SIZE) as usize;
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
    outl(BAR + QUEUE_PFN, (base >> 12) as u32);
    outb(BAR + STATUS, 7);

    let mut index = 0usize;
    while index < BUFFERS {
        write_desc(index, EVENTS[index].as_mut_ptr() as u64, 8, 2); // writable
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
    outw(BAR + QUEUE_NOTIFY, 0);

    READY = true;
    serial::write_str("virtio-input: ready\n");
    true
}

/// Drains completed events and queues decoded characters.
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
            if event_type == 1 && value == 1 {
                let character = translate(code);
                if character != 0 {
                    keyboard::push_byte(character);
                }
            }
            let avail = QUEUE.0.as_mut_ptr().add(AVAIL_OFFSET);
            let avail_slot = (AVAIL_IDX as usize) % QUEUE_SIZE_ACTUAL;
            core::ptr::write_volatile(avail.add(4 + avail_slot * 2) as *mut u16, id as u16);
            AVAIL_IDX = AVAIL_IDX.wrapping_add(1);
            core::ptr::write_volatile(avail.add(2) as *mut u16, AVAIL_IDX);
            outw(BAR + QUEUE_NOTIFY, 0);
        }
        USED_IDX = USED_IDX.wrapping_add(1);
        used_idx = core::ptr::read_volatile(used.add(2) as *const u16);
    }
}
