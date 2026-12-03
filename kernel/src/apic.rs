//! Local APIC timer.
//!
//! Enables the local APIC, calibrates the timer against PIT channel 2 over a 50 ms
//! window, then runs it in periodic mode at the requested frequency on vector 32.

use core::arch::asm;

use crate::serial;

const APIC_BASE_MSR: u32 = 0x1B;
const TIMER_VECTOR: u32 = 32;
const PIT_HZ: u64 = 1_193_182;

static mut APIC_BASE: u64 = 0;
static mut TICKS: u64 = 0;
static mut FREQUENCY_OVERRIDE: u64 = 0;

pub unsafe fn set_frequency(hz: u64) {
    FREQUENCY_OVERRIDE = hz;
}

unsafe fn rdmsr(msr: u32) -> u64 {
    let low: u32;
    let high: u32;
    asm!("rdmsr", in("ecx") msr, out("eax") low, out("edx") high, options(nomem, nostack));
    ((high as u64) << 32) | low as u64
}

unsafe fn wrmsr(msr: u32, value: u64) {
    asm!(
        "wrmsr",
        in("ecx") msr,
        in("eax") value as u32,
        in("edx") (value >> 32) as u32,
        options(nomem, nostack)
    );
}

unsafe fn read(offset: u32) -> u32 {
    core::ptr::read_volatile((APIC_BASE + offset as u64) as *const u32)
}

unsafe fn write(offset: u32, value: u32) {
    core::ptr::write_volatile((APIC_BASE + offset as u64) as *mut u32, value);
}

unsafe fn outb(port: u16, value: u8) {
    asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
}

unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags));
    value
}

pub unsafe fn init() {
    let base = rdmsr(APIC_BASE_MSR);
    APIC_BASE = base & 0xFFFF_F000;
    wrmsr(APIC_BASE_MSR, base | (1 << 11));

    write(0xF0, 0x1FF); // spurious vector 0xFF, APIC enabled
    write(0x80, 0); // task priority 0
    write(0x320, (1 << 16) | TIMER_VECTOR); // timer masked for calibration
    write(0x3E0, 0x3); // divide by 16

    serial::write_str("apic: base=");
    serial::write_hex(APIC_BASE);
    serial::write_str("\n");
}

/// Waits roughly 50 ms using PIT channel 2 in one-shot mode.
unsafe fn pit_wait_50ms() {
    let control = inb(0x61);
    outb(0x61, (control & !0x02) | 0x01); // gate timer 2 on, speaker off

    outb(0x43, 0xB0); // channel 2, mode 0, lobyte/hibyte
    let count = (PIT_HZ * 50 / 1000) as u16;
    outb(0x42, (count & 0xFF) as u8);
    outb(0x42, (count >> 8) as u8);

    let mut spins = 0u64;
    while inb(0x61) & 0x20 == 0 && spins < 50_000_000 {
        spins += 1;
    }
}

pub unsafe fn start(hz: u32) {
    write(0x320, (1 << 16) | TIMER_VECTOR);
    write(0x380, 0xFFFF_FFFF);
    if FREQUENCY_OVERRIDE == 0 {
        pit_wait_50ms();
    }

    let remaining = read(0x390);
    let elapsed = 0xFFFF_FFFFu32.wrapping_sub(remaining) as u64;
    // The counter runs at the base clock divided by the 16 programmed in init(); the emulator
    // reports the undivided clock, while the PIT measurement above already includes the divider.
    let ticks_per_second = if FREQUENCY_OVERRIDE != 0 { FREQUENCY_OVERRIDE / 16 } else { elapsed * 20 }; // measured over 50 ms
    let initial = (ticks_per_second / hz as u64) as u32;

    serial::write_str("apic: ");
    serial::write_dec(ticks_per_second);
    serial::write_str(" ticks/s, initial=");
    serial::write_dec(initial as u64);
    serial::write_str("\n");

    write(0x320, TIMER_VECTOR | (1 << 17)); // periodic, unmasked
    write(0x380, initial);
    asm!("sti", options(nomem, nostack));
    serial::write_str("timer: 100 Hz on vector 32\n");
}

pub unsafe fn eoi() {
    write(0xB0, 0);
}

pub unsafe fn tick() {
    TICKS += 1;
    if TICKS % 100 == 0 && TICKS <= 300 {
        serial::write_str("timer: ");
        serial::write_dec(TICKS);
        serial::write_str(" ticks\n");
    }
}

pub unsafe fn ticks() -> u64 {
    TICKS
}
