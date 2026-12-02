//! Modern virtio-net driver: rx queue 0, tx queue 1, polled. Proves the link with a DHCP
//! discover/offer exchange.

use crate::pci;
use crate::serial;

const QSZ: usize = 16;
const BUF: usize = 2048;
const QUEUE_BYTES: usize = 16384;
const HDR: usize = 12;

#[repr(align(4096))]
struct Q([u8; QUEUE_BYTES]);

static mut RXQ: Q = Q([0; QUEUE_BYTES]);
static mut TXQ: Q = Q([0; QUEUE_BYTES]);
static mut RXBUF: [[u8; BUF]; QSZ] = [[0; BUF]; QSZ];
static mut TXBUF: [u8; BUF] = [0; BUF];
static mut SIZE: [usize; 2] = [0; 2];
static mut AVAIL_IDX: [u16; 2] = [0; 2];
static mut USED_IDX: [u16; 2] = [0; 2];
static mut NOTIFY: [u64; 2] = [0; 2];
pub static mut MAC: [u8; 6] = [0; 6];
static mut READY: bool = false;

unsafe fn r8(a: u64) -> u8 { core::ptr::read_volatile(a as *const u8) }
unsafe fn r16(a: u64) -> u16 { core::ptr::read_volatile(a as *const u16) }
unsafe fn w8(a: u64, v: u8) { core::ptr::write_volatile(a as *mut u8, v) }
unsafe fn w16(a: u64, v: u16) { core::ptr::write_volatile(a as *mut u16, v) }
unsafe fn w32(a: u64, v: u32) { core::ptr::write_volatile(a as *mut u32, v) }
unsafe fn w64(a: u64, v: u64) { core::ptr::write_volatile(a as *mut u64, v) }

unsafe fn map(base: u64, len: u64) {
    let mut a = base & !0xFFF;
    let end = (base + len + 0xFFF) & !0xFFF;
    while a < end {
        if a >= 0x1_0000_0000 {
            crate::paging::map_high(a, a, true, false);
        } else {
            crate::paging::map_page(a, a, true, false);
        }
        a += 4096;
    }
}

unsafe fn cap_addr(device: u8, kind: u8) -> Option<u64> {
    let (bar, off, _) = pci::find_capability(device, kind)?;
    Some(pci::bar_address(device, bar)? + off as u64)
}

unsafe fn setup_queue(common: u64, notify_base: u64, mult: u32, index: u16, q: *mut Q) -> bool {
    w16(common + 22, index);
    let size = r16(common + 24) as usize;
    if size < QSZ {
        return false;
    }
    let idx = index as usize;
    SIZE[idx] = size;
    let base = (*q).0.as_mut_ptr();
    let avail_off = 16 * size;
    let used_off = (avail_off + 6 + 2 * size + 4095) & !4095;
    if used_off + 6 + 8 * size > QUEUE_BYTES {
        return false;
    }
    core::ptr::write_bytes(base, 0, QUEUE_BYTES);
    w64(common + 32, base as u64);
    w64(common + 40, base as u64 + avail_off as u64);
    w64(common + 48, base as u64 + used_off as u64);
    w16(common + 28, 1);
    NOTIFY[idx] = notify_base + r16(common + 30) as u64 * mult as u64;
    true
}

unsafe fn desc(q: *mut Q, i: usize, addr: u64, len: u32, flags: u16) {
    let d = (*q).0.as_mut_ptr().add(i * 16);
    core::ptr::write_volatile(d as *mut u64, addr);
    core::ptr::write_volatile(d.add(8) as *mut u32, len);
    core::ptr::write_volatile(d.add(12) as *mut u16, flags);
    core::ptr::write_volatile(d.add(14) as *mut u16, 0);
}

unsafe fn push_avail(q: *mut Q, which: usize, head: u16) {
    let avail = (*q).0.as_mut_ptr().add(16 * SIZE[which]);
    let slot = AVAIL_IDX[which] as usize % SIZE[which];
    core::ptr::write_volatile(avail.add(4 + slot * 2) as *mut u16, head);
    AVAIL_IDX[which] = AVAIL_IDX[which].wrapping_add(1);
    core::ptr::write_volatile(avail.add(2) as *mut u16, AVAIL_IDX[which]);
    w16(NOTIFY[which], which as u16);
}

unsafe fn used_ptr(q: *mut Q, which: usize) -> *mut u8 {
    let avail_off = 16 * SIZE[which];
    let used_off = (avail_off + 6 + 2 * SIZE[which] + 4095) & !4095;
    (*q).0.as_mut_ptr().add(used_off)
}

pub unsafe fn init(device: &pci::PciDevice) -> bool {
    let d = device.device;
    let (common, notify, cfg) = match (cap_addr(d, 1), cap_addr(d, 2), cap_addr(d, 4)) {
        (Some(c), Some(n), Some(g)) => (c, n, g),
        _ => return false,
    };
    let mult = pci::notify_multiplier(d);
    map(common, 0x1000);
    map(notify, 0x1000);
    map(cfg, 0x1000);

    w8(common + 20, 0);
    let mut spins = 0u32;
    while r8(common + 20) != 0 && spins < 1_000_000 {
        spins += 1;
    }
    w8(common + 20, 3);
    // Features: select word 1, accept VIRTIO_F_VERSION_1 (bit 32); MAC is bit 5 of word 0.
    w32(common + 8, 0);
    w32(common + 12, 1 << 5);
    w32(common + 8, 1);
    w32(common + 12, 1);
    w8(common + 20, 11);
    if r8(common + 20) & 8 == 0 {
        serial::write_str("virtio-net: features rejected\n");
        return false;
    }
    if !setup_queue(common, notify, mult, 0, &raw mut RXQ) || !setup_queue(common, notify, mult, 1, &raw mut TXQ) {
        serial::write_str("virtio-net: queue setup failed\n");
        return false;
    }
    let mut i = 0;
    while i < 6 {
        MAC[i] = r8(cfg + i as u64);
        i += 1;
    }
    w8(common + 20, 15);

    i = 0;
    while i < QSZ {
        desc(&raw mut RXQ, i, RXBUF[i].as_mut_ptr() as u64, BUF as u32, 2);
        push_avail(&raw mut RXQ, 0, i as u16);
        i += 1;
    }
    READY = true;
    serial::write_str("virtio-net: ready mac=");
    i = 0;
    while i < 6 {
        serial::write_hex(MAC[i] as u64);
        serial::write_str(if i < 5 { ":" } else { "\n" });
        i += 1;
    }
    true
}

/// Transmits one frame: `fill` writes `len` bytes after the virtio-net header.
pub unsafe fn transmit<R>(len: usize, fill: impl FnOnce(&mut [u8]) -> R) -> R {
    let buf = &raw mut TXBUF as *mut u8;
    core::ptr::write_bytes(buf, 0, HDR);
    let result = fill(core::slice::from_raw_parts_mut(buf.add(HDR), len.min(BUF - HDR)));
    desc(&raw mut TXQ, 0, buf as u64, (HDR + len) as u32, 0);
    push_avail(&raw mut TXQ, 1, 0);
    let used = used_ptr(&raw mut TXQ, 1);
    let mut spins = 0u32;
    while core::ptr::read_volatile(used.add(2) as *const u16) == USED_IDX[1] && spins < 5_000_000 {
        spins += 1;
    }
    USED_IDX[1] = USED_IDX[1].wrapping_add(1);
    result
}

/// Hands one received frame to `handle`, then recycles its buffer. Returns false if idle.
pub unsafe fn receive(handle: impl FnOnce(&[u8])) -> bool {
    if !READY {
        return false;
    }
    let used = used_ptr(&raw mut RXQ, 0);
    if core::ptr::read_volatile(used.add(2) as *const u16) == USED_IDX[0] {
        return false;
    }
    let slot = USED_IDX[0] as usize % SIZE[0];
    let id = core::ptr::read_volatile(used.add(4 + slot * 8) as *const u32) as usize;
    let len = core::ptr::read_volatile(used.add(8 + slot * 8) as *const u32) as usize;
    if id < QSZ {
        if len > HDR {
            handle(&RXBUF[id][HDR..len.min(BUF)]);
        }
        push_avail(&raw mut RXQ, 0, id as u16);
    }
    USED_IDX[0] = USED_IDX[0].wrapping_add(1);
    true
}

pub fn ready() -> bool {
    unsafe { READY }
}
