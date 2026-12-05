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
pub const OP_FETCH_START: u32 = 50;
pub const OP_FETCH_POLL: u32 = 51;
pub const OP_FETCH_READ: u32 = 52;
pub const OP_FETCH_CLOSE: u32 = 53;
pub const OP_FETCH_INFO: u32 = 54;
pub const OP_WS_OPEN: u32 = 55;
pub const OP_WS_SEND: u32 = 56;
pub const OP_WS_RECV: u32 = 57;
pub const OP_WS_CLOSE: u32 = 58;
pub const OP_POWEROFF: u32 = 11;
pub const OP_BLK_WRITE: u32 = 13;
pub const OP_CLIP_READ: u32 = 14;
pub const OP_CLIP_WRITE: u32 = 15;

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

pub unsafe fn read_sector(sector: u64, out: *mut u8) -> bool {
    call(OP_BLK_READ, sector, 1, out as u64, 0) == 0
}

pub unsafe fn write_sector(sector: u64, data: *const u8) -> bool {
    call(OP_BLK_WRITE, sector, 1, data as u64, 0) == 0
}

pub unsafe fn write_sectors(sector: u64, data: *const u8, count: u64) -> bool {
    call(OP_BLK_WRITE, sector, count, data as u64, 0) == 0
}