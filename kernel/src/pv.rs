//! Paravirtual doorbell used when TinyOS runs under its own Windows emulator.
//!
//! The kernel fills a `Call` record in its own memory and writes the record's address to
//! I/O port 0x600. The emulator executes the operation synchronously, writes the result
//! into the record and resumes the guest. There are no queues, interrupts or PCI.

use core::arch::asm;

const DOORBELL: u16 = 0x600;

pub const OP_BLK_READ: u32 = 1;
pub const OP_NET_RESOLVE: u32 = 4;
pub const OP_NET_CONNECT: u32 = 5;
pub const OP_NET_SEND: u32 = 6;
pub const OP_NET_RECV: u32 = 7;
pub const OP_NET_CLOSE: u32 = 8;
pub const OP_NET_HTTPS: u32 = 40;
pub const OP_TIME: u32 = 41;
pub const OP_POWEROFF: u32 = 11;
pub const OP_BLK_WRITE: u32 = 13;
pub const OP_CLIP_READ: u32 = 14;
pub const OP_CLIP_WRITE: u32 = 15;
pub const OP_WEB_NAVIGATE: u32 = 50;
pub const OP_WEB_FRAME: u32 = 51;
pub const OP_WEB_INPUT: u32 = 52;

#[repr(C, align(64))]
struct Call {
    op: u32,
    pad: u32,
    result: i64,
    a: u64,
    b: u64,
    c: u64,
    d: u64,
}

static mut CALL: Call = Call { op: 0, pad: 0, result: 0, a: 0, b: 0, c: 0, d: 0 };
static mut PRESENT: bool = false;

pub fn set_present(present: bool) {
    unsafe { PRESENT = present }
}

pub fn present() -> bool {
    unsafe { PRESENT }
}

/// Performs one operation and returns its signed result.
pub unsafe fn call(op: u32, a: u64, b: u64, c: u64, d: u64) -> i64 {
    let record = &raw mut CALL;
    core::ptr::write_volatile(&raw mut (*record).op, op);
    core::ptr::write_volatile(&raw mut (*record).result, 0);
    core::ptr::write_volatile(&raw mut (*record).a, a);
    core::ptr::write_volatile(&raw mut (*record).b, b);
    core::ptr::write_volatile(&raw mut (*record).c, c);
    core::ptr::write_volatile(&raw mut (*record).d, d);
    asm!("out dx, eax", in("dx") DOORBELL, in("eax") record as u32, options(nostack, preserves_flags));
    core::ptr::read_volatile(&raw const (*record).result)
}

/// Asks the host's browser to open `url`.
pub unsafe fn web_navigate(url: &[u8]) -> i64 {
    call(OP_WEB_NAVIGATE, url.as_ptr() as u64, url.len() as u64, 0, 0)
}

/// Copies the host browser's newest picture into `buffer` (`0x00RRGGBB` words). Returns -1 when
/// there is no host browser, 0 when nothing is newer than `last_seq`, otherwise
/// `seq << 25 | loading << 24 | width << 12 | height`.
pub unsafe fn web_frame(buffer: *mut u32, words: usize, last_seq: u64) -> i64 {
    call(OP_WEB_FRAME, buffer as u64, words as u64, last_seq, 0)
}

/// The address of the page the host browser is showing (up to `capacity` bytes).
pub unsafe fn web_url(buffer: *mut u8, capacity: usize) -> i64 {
    call(53, buffer as u64, capacity as u64, 0, 0)
}

/// kind: 0 pointer move, 1 left down, 2 left up, 3 wheel (delta > 0 scrolls up), 4 key (x = code),
/// 5 back, 6 reload, 7 resize (x = width, y = height).
pub unsafe fn web_input(kind: u64, x: i32, y: i32, delta: i32) -> i64 {
    call(OP_WEB_INPUT, kind, x as u32 as u64, (y as u32 as u64) | ((delta as u32 as u64) << 32), 0)
}

pub unsafe fn read_sector(sector: u64, out: *mut u8) -> bool {
    call(OP_BLK_READ, sector, 1, out as u64, 0) == 0
}

pub unsafe fn write_sector(sector: u64, data: *const u8) -> bool {
    call(OP_BLK_WRITE, sector, 1, data as u64, 0) == 0
}

pub unsafe fn write_sectors(sector: u64, data: *const u8, count: u64) -> bool {
    call(OP_BLK_WRITE, sector, count, data as u64, 0) == 0
}