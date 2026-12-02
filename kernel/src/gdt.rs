//! Kernel GDT and TSS.
//!
//! Layout: 0x08 kernel code, 0x10 kernel data, 0x18 user data, 0x20 user code,
//! 0x28 TSS. The order matches what `sysret` expects (data before code for the user
//! pair). The TSS supplies RSP0 for ring-3 to ring-0 transitions.

use core::arch::{asm, global_asm};

use crate::serial;

global_asm!(include_str!("gdt.s"));

#[repr(C, packed)]
struct GdtPointer {
    limit: u16,
    base: u64,
}

#[repr(C, packed)]
struct Tss {
    reserved0: u32,
    rsp0: u64,
    rsp1: u64,
    rsp2: u64,
    reserved1: u64,
    ist: [u64; 7],
    reserved2: u64,
    reserved3: u16,
    iomap_base: u16,
}

#[repr(align(16))]
struct KernelStack([u8; 16384]);

static mut KSTACK: KernelStack = KernelStack([0; 16384]);

static mut TSS: Tss = Tss {
    reserved0: 0,
    rsp0: 0,
    rsp1: 0,
    rsp2: 0,
    reserved1: 0,
    ist: [0; 7],
    reserved2: 0,
    reserved3: 0,
    iomap_base: core::mem::size_of::<Tss>() as u16,
};

static mut GDT: [u64; 8] = [0; 8];

const KCODE: u64 = 0x00AF_9A00_0000_FFFF;
const KDATA: u64 = 0x00CF_9200_0000_FFFF;
const UDATA: u64 = 0x00CF_F200_0000_FFFF;
const UCODE: u64 = 0x00AF_FA00_0000_FFFF;

extern "C" {
    fn gdt_reload();
}

pub unsafe fn init() {
    asm!("cli", options(nomem, nostack));

    GDT[0] = 0;
    GDT[1] = KCODE;
    GDT[2] = KDATA;
    GDT[3] = UDATA;
    GDT[4] = UCODE;

    let tss_base = &TSS as *const Tss as u64;
    let tss_limit = (core::mem::size_of::<Tss>() - 1) as u64;
    GDT[5] = (tss_limit & 0xFFFF)
        | ((tss_base & 0xFF_FFFF) << 16)
        | (0x89 << 40)
        | (((tss_limit >> 16) & 0xF) << 48)
        | (((tss_base >> 24) & 0xFF) << 56);
    GDT[6] = tss_base >> 32;
    GDT[7] = 0;

    let stack_top = KSTACK.0.as_ptr() as u64 + KSTACK.0.len() as u64;
    TSS.rsp0 = stack_top;

    let pointer = GdtPointer {
        limit: (core::mem::size_of::<[u64; 8]>() - 1) as u16,
        base: &GDT as *const [u64; 8] as u64,
    };
    asm!("lgdt [{}]", in(reg) &pointer, options(readonly, nostack));
    gdt_reload();
    asm!("ltr {0:x}", in(reg) 0x28u16, options(nomem, nostack));

    serial::write_str("gdt: loaded, tss rsp0=");
    serial::write_hex(stack_top);
    serial::write_str("\n");
}
