//! PS/2 keyboard driver (i8042, scancode set 1) with a small ring buffer.
//!
//! IRQ1 is delivered through the legacy PIC; the IDT vector 33 stub calls `handle`.

use core::arch::asm;

static mut BUFFER: [u8; 256] = [0; 256];
static mut HEAD: usize = 0;
static mut TAIL: usize = 0;

fn inb(port: u16) -> u8 {
    let value: u8;
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags));
    }
    value
}

fn outb(port: u16, value: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
    }
}

/// Unmasks IRQ1 (keyboard) and the PIC cascade IRQ2.
pub unsafe fn init() {
    let mask = inb(0x21);
    outb(0x21, mask & !0x06);
}

fn translate(code: u8) -> u8 {
    match code {
        0x1E => b'a',
        0x30 => b'b',
        0x2E => b'c',
        0x20 => b'd',
        0x12 => b'e',
        0x21 => b'f',
        0x22 => b'g',
        0x23 => b'h',
        0x17 => b'i',
        0x24 => b'j',
        0x25 => b'k',
        0x26 => b'l',
        0x32 => b'm',
        0x31 => b'n',
        0x18 => b'o',
        0x19 => b'p',
        0x10 => b'q',
        0x13 => b'r',
        0x1F => b's',
        0x14 => b't',
        0x16 => b'u',
        0x2F => b'v',
        0x11 => b'w',
        0x2D => b'x',
        0x15 => b'y',
        0x2C => b'z',
        0x02 => b'1',
        0x03 => b'2',
        0x04 => b'3',
        0x05 => b'4',
        0x06 => b'5',
        0x07 => b'6',
        0x08 => b'7',
        0x09 => b'8',
        0x0A => b'9',
        0x0B => b'0',
        0x39 => b' ',
        0x1C => b'\n',
        0x0E => 0x08, // backspace
        0x0F => b'\t',
        _ => 0,
    }
}

unsafe fn push(byte: u8) {
    let next = (HEAD + 1) % BUFFER.len();
    if next != TAIL {
        BUFFER[HEAD] = byte;
        HEAD = next;
    }
}

pub unsafe fn handle() {
    let code = inb(0x60);
    if code < 0x80 {
        let translated = translate(code);
        if translated != 0 {
            push(translated);
        }
    }
}

pub unsafe fn read_byte() -> Option<u8> {
    if TAIL == HEAD {
        return None;
    }
    let byte = BUFFER[TAIL];
    TAIL = (TAIL + 1) % BUFFER.len();
    Some(byte)
}
