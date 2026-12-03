//! CMOS real-time clock: the wall-clock source on QEMU and real hardware.
//! Under the emulator the host clock comes through the paravirtual interface instead.

use core::arch::asm;

unsafe fn outb(port: u16, value: u8) {
    asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
}

unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    asm!("in al, dx", out("al") value, in("dx") port, options(nomem, nostack, preserves_flags));
    value
}

unsafe fn read(register: u8) -> u8 {
    outb(0x70, register);
    inb(0x71)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Unix seconds from the CMOS clock, or None when it does not look like a real date
/// (an emulator without a CMOS returns 0xFF or zeros).
pub unsafe fn unix_time() -> Option<u64> {
    let mut spins = 0;
    while read(0x0A) & 0x80 != 0 && spins < 100_000 {
        spins += 1;
    }
    let status_b = read(0x0B);
    let binary = status_b & 0x04 != 0;
    let decode = |value: u8| if binary { value as i64 } else { ((value >> 4) * 10 + (value & 0x0F)) as i64 };
    let (second, minute, hour_raw) = (read(0x00), read(0x02), read(0x04));
    let pm = hour_raw & 0x80 != 0;
    let mut hour = decode(hour_raw & 0x7F);
    if status_b & 0x02 == 0 {
        hour %= 12;
        if pm {
            hour += 12;
        }
    }
    let (day, month, year) = (decode(read(0x07)), decode(read(0x08)), decode(read(0x09)));
    let century = decode(read(0x32));
    let full_year = if century >= 19 { century * 100 + year } else { 2000 + year };
    if !(2024..=2100).contains(&full_year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 {
        return None;
    }
    let days = days_from_civil(full_year, month, day);
    Some((days * 86_400 + hour * 3_600 + decode(minute) * 60 + decode(second)) as u64)
}
