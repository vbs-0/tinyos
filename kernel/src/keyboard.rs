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

/// Remaps the legacy PIC to 0x20/0x28 and unmasks IRQ1 (keyboard) plus the cascade.
pub unsafe fn init() {
    // Enable IRQ1 in the i8042 command byte (firmware may leave it disabled).
    outb(0x64, 0x20);
    let mut spins = 0u32;
    while inb(0x64) & 1 == 0 && spins < 100_000 {
        spins += 1;
    }
    let mut command = inb(0x60);
    command |= 0x01; // enable keyboard interrupt
    outb(0x64, 0x60);
    spins = 0;
    while inb(0x64) & 2 != 0 && spins < 100_000 {
        spins += 1;
    }
    outb(0x60, command);

    // Enable the keyboard interface and drain any bytes left by firmware.
    outb(0x64, 0xAE);
    while inb(0x64) & 1 != 0 {
        let _ = inb(0x60);
    }

    // ICW1: begin initialization, cascade mode.
    outb(0x20, 0x11);
    outb(0xA0, 0x11);
    // ICW2: vector offsets.
    outb(0x21, 0x20);
    outb(0xA1, 0x28);
    // ICW3: cascade wiring.
    outb(0x21, 0x04);
    outb(0xA1, 0x02);
    // ICW4: 8086 mode.
    outb(0x21, 0x01);
    outb(0xA1, 0x01);
    // Mask everything except IRQ1 and the cascade IRQ2 on the master.
    outb(0x21, 0xF9);
    outb(0xA1, 0xFF);

    // q35 firmware may route ISA IRQ1 through the IOAPIC instead of the PIC.
    // GSI1 -> vector 33, fixed delivery, unmasked, destination APIC 0.
    ioapic_write(0x12, 0x0000_0021);
    ioapic_write(0x13, 0);
}

unsafe fn ioapic_write(register: u32, value: u32) {
    let select = 0xFEC0_0000u64 as *mut u32;
    let window = 0xFEC0_0010u64 as *mut u32;
    core::ptr::write_volatile(select, register);
    core::ptr::write_volatile(window, value);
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

pub unsafe fn push_byte(byte: u8) {
    push(byte);
}

pub unsafe fn has_byte() -> bool {
    TAIL != HEAD
}

pub unsafe fn read_byte() -> Option<u8> {
    if TAIL == HEAD {
        return None;
    }
    let byte = BUFFER[TAIL];
    TAIL = (TAIL + 1) % BUFFER.len();
    Some(byte)
}

// ---------------------------------------------------------------- polled PS/2

static mut SHIFT: bool = false;
static mut EXTENDED: bool = false;
static mut PACKET: [u8; 3] = [0; 3];
static mut PACKET_LEN: usize = 0;
static mut MOUSE: (i32, i32, u8) = (0, 0, 0);

fn scancode(code: u8) -> u8 {
    match code {
        0x02 => b'1', 0x03 => b'2', 0x04 => b'3', 0x05 => b'4', 0x06 => b'5', 0x07 => b'6',
        0x08 => b'7', 0x09 => b'8', 0x0A => b'9', 0x0B => b'0', 0x0C => b'-', 0x0D => b'=',
        0x10 => b'q', 0x11 => b'w', 0x12 => b'e', 0x13 => b'r', 0x14 => b't', 0x15 => b'y',
        0x16 => b'u', 0x17 => b'i', 0x18 => b'o', 0x19 => b'p', 0x1A => b'[', 0x1B => b']',
        0x1E => b'a', 0x1F => b's', 0x20 => b'd', 0x21 => b'f', 0x22 => b'g', 0x23 => b'h',
        0x24 => b'j', 0x25 => b'k', 0x26 => b'l', 0x27 => b';', 0x28 => b'\'', 0x29 => b'`',
        0x2B => b'\\', 0x2C => b'z', 0x2D => b'x', 0x2E => b'c', 0x2F => b'v', 0x30 => b'b',
        0x31 => b'n', 0x32 => b'm', 0x33 => b',', 0x34 => b'.', 0x35 => b'/',
        0x39 => b' ', 0x1C => b'\n', 0x0E => 8,
        _ => 0,
    }
}

fn shifted(code: u8) -> u8 {
    match scancode(code) {
        b'1' => b'!', b'2' => b'@', b'3' => b'#', b'4' => b'$', b'5' => b'%', b'6' => b'^',
        b'7' => b'&', b'8' => b'*', b'9' => b'(', b'0' => b')', b'-' => b'_', b'=' => b'+',
        b'[' => b'{', b']' => b'}', b';' => b':', b'\'' => b'"', b'`' => b'~', b'\\' => b'|',
        b',' => b'<', b'.' => b'>', b'/' => b'?',
        c if c.is_ascii_lowercase() => c - 32,
        c => c,
    }
}

unsafe fn keyboard_byte(byte: u8) {
    if byte == 0x2A || byte == 0x36 {
        SHIFT = true;
        return;
    }
    if byte == 0xAA || byte == 0xB6 {
        SHIFT = false;
        return;
    }
    if byte == 0xE0 {
        EXTENDED = true;
        return;
    }
    let released = byte & 0x80 != 0;
    let code = byte & 0x7F;
    if EXTENDED {
        EXTENDED = false;
        return;
    }
    if released {
        return;
    }
    let character = if SHIFT { shifted(code) } else { scancode(code) };
    if character != 0 {
        push(character);
    }
}

unsafe fn mouse_byte(byte: u8) {
    if PACKET_LEN == 0 && byte & 0x08 == 0 {
        return;
    }
    PACKET[PACKET_LEN] = byte;
    PACKET_LEN += 1;
    if PACKET_LEN < 3 {
        return;
    }
    PACKET_LEN = 0;
    let flags = PACKET[0];
    let dx = PACKET[1] as i8 as i32;
    let dy = PACKET[2] as i8 as i32;
    let buttons = flags & 0x07;
    MOUSE.0 = (MOUSE.0 + dx).clamp(0, 1279);
    MOUSE.1 = (MOUSE.1 - dy).clamp(0, 799);
    MOUSE.2 = buttons;
}

/// Drains the i8042 output buffer. Interrupts stay masked; this is pure polling.
pub unsafe fn poll_ps2() {
    // The emulator has no i8042: its unclaimed ports read back 0xFF, which would look like 64
    // mouse bytes per call and cost 128 VM exits every time the idle loop polls.
    if crate::pv::present() {
        return;
    }
    let mut guard = 0;
    while guard < 64 {
        let status = inb(0x64);
        if status & 1 == 0 {
            break;
        }
        let data = inb(0x60);
        if status & 0x20 != 0 {
            mouse_byte(data);
        } else {
            keyboard_byte(data);
        }
        guard += 1;
    }
}

pub unsafe fn mouse_state() -> (i32, i32, u8) {
    MOUSE
}

/// Enables the keyboard and the auxiliary (mouse) device for polling.
pub unsafe fn init_polled() {
    outb(0x64, 0xAD);
    outb(0x64, 0xA7);
    while inb(0x64) & 1 != 0 {
        let _ = inb(0x60);
    }
    outb(0x64, 0xAE);
    outb(0x64, 0xA8);
    // Enable data reporting on the mouse.
    outb(0x64, 0xD4);
    outb(0x60, 0xF4);
    // Keep IRQ1/IRQ12 masked in the command byte: polling only.
    outb(0x64, 0x20);
    let mut spins = 0u32;
    while inb(0x64) & 1 == 0 && spins < 100_000 {
        spins += 1;
    }
    let command = (inb(0x60) & !0x03) | 0x30;
    outb(0x64, 0x60);
    outb(0x60, command);
    // Drain the mouse's acknowledge so it is not mistaken for a packet.
    for _ in 0..16 {
        if inb(0x64) & 1 == 0 {
            break;
        }
        let _ = inb(0x60);
    }
}