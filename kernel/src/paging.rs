//! Kernel page tables.
//!
//! M1 builds a 4 GiB identity map with 2 MiB pages. Every page is NX by default; the
//! 2 MiB region containing the loaded kernel image is executable. This is the first
//! W^X step: data cannot execute, code can. Per-section 4 KiB W^X is the next refinement.
//!
//! Higher-half relocation is deferred: the UEFI target uses the small code model and is
//! linked at its load address, so jumping to a high-half alias needs a relink (M2).

use core::arch::asm;

use crate::serial;

#[repr(C, align(4096))]
#[derive(Clone, Copy)]
struct PageTable {
    entries: [u64; 512],
}

static mut PML4: PageTable = PageTable { entries: [0; 512] };
static mut PDPT: PageTable = PageTable { entries: [0; 512] };
static mut PD: [PageTable; 4] = [PageTable { entries: [0; 512] }; 4];

const PRESENT: u64 = 1 << 0;
const WRITABLE: u64 = 1 << 1;
const HUGE: u64 = 1 << 7;
const NX: u64 = 1 << 63;
const PAGE_2MIB: u64 = 0x20_0000;
const ONE_GIB: u64 = 0x4000_0000;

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

/// Builds the tables and loads CR3. `image_start..image_end` is made executable.
pub unsafe fn init(image_start: u64, image_end: u64) {
    for entry in PML4.entries.iter_mut() {
        *entry = 0;
    }
    for entry in PDPT.entries.iter_mut() {
        *entry = 0;
    }
    for table in PD.iter_mut() {
        for entry in table.entries.iter_mut() {
            *entry = 0;
        }
    }

    PML4.entries[0] = (&PDPT as *const PageTable as u64) | PRESENT | WRITABLE;

    let mut gib = 0usize;
    while gib < 4 {
        PDPT.entries[gib] = (&PD[gib] as *const PageTable as u64) | PRESENT | WRITABLE;
        let mut slot = 0usize;
        while slot < 512 {
            let physical = gib as u64 * ONE_GIB + slot as u64 * PAGE_2MIB;
            let mut flags = PRESENT | WRITABLE | HUGE | NX;
            if physical < image_end && physical + PAGE_2MIB > image_start {
                flags &= !NX;
            }
            PD[gib].entries[slot] = physical | flags;
            slot += 1;
        }
        gib += 1;
    }

    // Enable no-execute support before loading the new CR3.
    let efer = rdmsr(0xC000_0080);
    wrmsr(0xC000_0080, efer | (1 << 11));

    let cr3 = &PML4 as *const PageTable as u64;
    asm!("mov cr3, {}", in(reg) cr3, options(nostack, preserves_flags));

    serial::write_str("paging: enabled, cr3=");
    serial::write_hex(cr3);
    serial::write_str(", 4 GiB identity, NX default\n");
}
