use core::arch::asm;

const COM1: u16 = 0x3F8;

#[inline]
unsafe fn outb(port: u16, value: u8) {
    asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
}

#[inline]
unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags));
    value
}

pub fn init() {
    unsafe {
        outb(COM1 + 1, 0x00);
        outb(COM1 + 3, 0x80);
        outb(COM1 + 0, 0x03);
        outb(COM1 + 1, 0x00);
        outb(COM1 + 3, 0x03);
        outb(COM1 + 2, 0xC7);
        outb(COM1 + 4, 0x0B);
    }
}

fn wait_tx() {
    unsafe {
        while inb(COM1 + 5) & 0x20 == 0 {}
    }
}

pub fn write_byte(byte: u8) {
    wait_tx();
    unsafe { outb(COM1, byte) }
}

pub fn write_str(text: &str) {
    for byte in text.bytes() {
        write_byte(byte);
    }
}

pub fn write_hex(mut value: u64) {    write_str("0x");
    if value == 0 {
        write_byte(b'0');
        return;
    }
    let mut buffer = [0u8; 16];
    let mut index = buffer.len();
    while value > 0 {
        index -= 1;
        let digit = (value & 0xF) as u8;
        buffer[index] = if digit < 10 { b'0' + digit } else { b'a' + digit - 10 };
        value >>= 4;
    }
    for &byte in &buffer[index..] {
        write_byte(byte);
    }
}

pub fn write_dec(mut value: u64) {
    if value == 0 {
        write_byte(b'0');
        return;
    }
    let mut buffer = [0u8; 20];
    let mut index = buffer.len();
    while value > 0 {
        index -= 1;
        buffer[index] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    for &byte in &buffer[index..] {
        write_byte(byte);
    }
}

/// Non-blocking read from COM1. Returns None when no byte is waiting.
pub fn has_byte() -> bool {
    unsafe { inb(COM1 + 5) & 1 != 0 }
}

pub fn read_byte() -> Option<u8> {
    unsafe {
        if inb(COM1 + 5) & 1 != 0 {
            Some(inb(COM1))
        } else {
            None
        }
    }
}
