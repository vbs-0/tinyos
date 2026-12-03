//! A window a Linux program can draw into: one pixel buffer the desktop shows in a window, plus
//! the keyboard and pointer events that happen over it. Programs reach it through syscalls
//! 520 open(width, height) -> pixels, 521 update, 522 event(record, timeout_ms), 523 close.
//!
//! Pixels are `0x00RRGGBB` words, row after row with no padding. An event record is four
//! little-endian u32 words: kind, x, y, value.

use crate::{desktop, exec};

/// x = key code: ASCII, or 0x81-0x84 for up, down, left, right.
pub const KEY: u32 = 1;
/// x, y = pointer position inside the window.
pub const MOTION: u32 = 2;
/// x, y = pointer position; value = button (1 left, 2 middle, 3 right, 4 wheel up, 5 wheel
/// down), plus 0x100 when the button went down.
pub const BUTTON: u32 = 3;
/// The window's close button was pressed.
pub const CLOSE: u32 = 4;

#[derive(Clone, Copy)]
pub struct Event {
    pub kind: u32,
    pub x: i32,
    pub y: i32,
    pub value: u32,
}

const QUEUE: usize = 128;
const NO_EVENT: Event = Event { kind: 0, x: 0, y: 0, value: 0 };

static mut OPEN: bool = false;
static mut WIDTH: usize = 0;
static mut HEIGHT: usize = 0;
static mut PIXELS: u64 = 0;
static mut EVENTS: [Event; QUEUE] = [NO_EVENT; QUEUE];
static mut HEAD: usize = 0;
static mut TAIL: usize = 0;

pub fn is_open() -> bool {
    unsafe { OPEN }
}

pub fn size() -> (usize, usize) {
    unsafe { (WIDTH, HEIGHT) }
}

/// The program's pixel buffer, valid while the window is open.
pub fn pixels() -> *const u32 {
    unsafe { PIXELS as *const u32 }
}

/// Opens the window, or resizes it, and returns the program's address of the pixel buffer.
pub unsafe fn open(width: u64, height: u64) -> i64 {
    if !exec::active() {
        return -1;
    }
    let (width, height) = ((width as usize).clamp(64, 1272), (height as usize).clamp(64, 728));
    if OPEN && (width, height) == (WIDTH, HEIGHT) {
        return PIXELS as i64;
    }
    let pixels = exec::sys_mmap(0, (width * height * 4) as u64, 3, 0x22, u64::MAX, 0);
    if pixels < 0 {
        return pixels;
    }
    (PIXELS, WIDTH, HEIGHT) = (pixels as u64, width, height);
    HEAD = 0;
    TAIL = 0;
    OPEN = true;
    desktop::gfx_window(width as i32, height as i32);
    pixels
}

/// Closes the window; the program's memory is released by the caller.
pub unsafe fn close() {
    if OPEN {
        OPEN = false;
        desktop::gfx_window_close();
    }
}

pub unsafe fn push(event: Event) {
    if !OPEN {
        return;
    }
    // A pointer move replaces an unread one, so a fast pointer cannot flood the queue.
    if event.kind == MOTION && HEAD != TAIL {
        let last = (TAIL + QUEUE - 1) % QUEUE;
        if EVENTS[last].kind == MOTION {
            EVENTS[last] = event;
            return;
        }
    }
    let next = (TAIL + 1) % QUEUE;
    if next != HEAD {
        EVENTS[TAIL] = event;
        TAIL = next;
    }
}

pub unsafe fn pop() -> Option<Event> {
    if HEAD == TAIL {
        return None;
    }
    let event = EVENTS[HEAD];
    HEAD = (HEAD + 1) % QUEUE;
    Some(event)
}
