//! Interrupt descriptor table and exception stubs.
//!
//! All 256 vectors point at a default stub; vectors 0-31 use dedicated stubs that know
//! whether the CPU pushed an error code. `int3` prints and resumes; every other exception
//! prints and halts.

use core::arch::{asm, global_asm};

use crate::serial;

global_asm!(include_str!("interrupts.s"));

#[repr(C, packed)]
struct IdtPointer {
    limit: u16,
    base: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct IdtEntry {
    offset_low: u16,
    selector: u16,
    ist: u8,
    type_attr: u8,
    offset_mid: u16,
    offset_high: u32,
    reserved: u32,
}

const EMPTY_ENTRY: IdtEntry = IdtEntry {
    offset_low: 0,
    selector: 0,
    ist: 0,
    type_attr: 0,
    offset_mid: 0,
    offset_high: 0,
    reserved: 0,
};

static mut IDT: [IdtEntry; 256] = [EMPTY_ENTRY; 256];

extern "C" {
    static isr_table: [u64; 35];
}

fn gate(handler: u64, selector: u16) -> IdtEntry {
    IdtEntry {
        offset_low: handler as u16,
        selector,
        ist: 0,
        type_attr: 0x8E, // present, DPL 0, 64-bit interrupt gate
        offset_mid: (handler >> 16) as u16,
        offset_high: (handler >> 32) as u32,
        reserved: 0,
    }
}

pub unsafe fn init() {
    let code_selector: u16;
    asm!("mov {0:x}, cs", out(reg) code_selector, options(nomem, nostack));

    let handlers = &isr_table as *const [u64; 35] as *const u64;
    let default_handler = *handlers.add(34);

    let mut vector = 0usize;
    while vector < 34 {
        IDT[vector] = gate(*handlers.add(vector), code_selector);
        vector += 1;
    }
    while vector < 256 {
        IDT[vector] = gate(default_handler, code_selector);
        vector += 1;
    }

    let pointer = IdtPointer {
        limit: (core::mem::size_of::<[IdtEntry; 256]>() - 1) as u16,
        base: &IDT as *const [IdtEntry; 256] as u64,
    };
    // Keep interrupts masked until the APIC timer is configured; a spurious IRQ would
    // otherwise land on the default stub and halt.
    asm!("cli", options(nomem, nostack));
    asm!("lidt [{}]", in(reg) &pointer, options(readonly, nostack));

    serial::write_str("idt: loaded 256 vectors\n");
}

#[no_mangle]
pub extern "sysv64" fn isr_dispatch(frame: *mut u64) {
    let vector = unsafe { *frame.add(15) };
    let error = unsafe { *frame.add(16) };
    let rip = unsafe { *frame.add(17) };

    if vector == 32 {
        unsafe {
            crate::proc::sample_tick(*frame.add(18));
            crate::apic::tick();
            crate::apic::eoi();
        }
        return;
    }

    if vector == 33 {
        unsafe {
            crate::keyboard::handle();
            core::arch::asm!("out dx, al", in("dx") 0x20u16, in("al") 0x20u8, options(nomem, nostack, preserves_flags));
        }
        return;
    }

    if unsafe { *frame.add(18) } & 3 == 3 {
        serial::write_str("child fault: vector ");
        serial::write_dec(vector);
        serial::write_str(" err=");
        serial::write_dec(error);
        serial::write_str(" rip=");
        serial::write_hex(rip);
        let cr2: u64;
        unsafe { asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack, preserves_flags)) };
        serial::write_str(" cr2=");
        serial::write_hex(cr2);
        let user_rsp = unsafe { *frame.add(20) };
        serial::write_str(" rsp=");
        serial::write_hex(user_rsp);
        serial::write_str(" stack:");
        let mut at = 0u64;
        while at < 6 {
            serial::write_str(" ");
            serial::write_hex(unsafe { core::ptr::read_volatile((user_rsp + at * 8) as *const u64) });
            at += 1;
        }
        serial::write_str("\n");
        if crate::exec::active() {
            unsafe { crate::exec::kill(-11) };
        }
        serial::write_str("user fault outside a child; halting\n");
        loop {
            unsafe { asm!("hlt", options(nomem, nostack, preserves_flags)) }
        }
    }

    if unsafe { *frame.add(18) } & 3 == 0 {
        let rsp: u64;
        unsafe { asm!("mov {}, rsp", out(reg) rsp, options(nomem, nostack, preserves_flags)) };
        serial::write_str("kernel fault rsp=");
        serial::write_hex(rsp);
        serial::write_str(" stack:");
        let mut at = 0usize;
        while at < 6 {
            serial::write_str(" ");
            serial::write_hex(unsafe { core::ptr::read_volatile((rsp + (at as u64) * 8) as *const u64) });
            at += 1;
        }
        serial::write_str("\n");
        let cr2: u64;
        unsafe { asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack, preserves_flags)) };
        serial::write_str("kernel fault cr2=");
        serial::write_hex(cr2);
        serial::write_str("\n");
    }
    serial::write_str("exception ");
    serial::write_dec(vector);
    serial::write_str(" err=");
    serial::write_dec(error);
    serial::write_str(" rip=");
    serial::write_hex(rip);
    serial::write_str("\n");

    if vector == 3 {
        return;
    }
    loop {
        unsafe { asm!("hlt", options(nomem, nostack, preserves_flags)) }
    }
}

