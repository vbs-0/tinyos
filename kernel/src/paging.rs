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
const USER: u64 = 1 << 2;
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

pub unsafe fn leaf_entry(vaddr: u64) -> u64 {
    let gib = (vaddr / ONE_GIB) as usize;
    let pd_slot = ((vaddr % ONE_GIB) / PAGE_2MIB) as usize;
    let entry = PD[gib].entries[pd_slot];
    if entry & HUGE != 0 {
        return entry;
    }
    let table_phys = entry & !0xFFFu64;
    if table_phys == 0 {
        return 0;
    }
    let table = table_phys as *const PageTable;
    (*table).entries[((vaddr % PAGE_2MIB) / 4096) as usize]
}

pub unsafe fn translate(vaddr: u64) -> Option<(u64, bool, bool)> {
    let entry = leaf_entry(vaddr);
    if entry & PRESENT == 0 {
        return None;
    }
    let writable = entry & WRITABLE != 0;
    let executable = entry & NX == 0;
    let physical = if entry & HUGE != 0 {
        (entry & 0x000F_FFFF_FFE0_0000u64) + (vaddr & 0x1F_FFFF)
    } else {
        entry & 0x000F_FFFF_FFFF_F000u64
    };
    Some((physical, writable, executable))
}

/// Maps one 4 KiB page at any canonical address, allocating PML4/PDPT/PD/PT levels as
/// needed. Used for device MMIO regions above the 4 GiB identity map.
pub unsafe fn map_high(vaddr: u64, phys: u64, writable: bool, executable: bool) -> bool {
    let pml4_idx = ((vaddr >> 39) & 0x1FF) as usize;
    let pdpt_idx = ((vaddr >> 30) & 0x1FF) as usize;
    let pd_idx = ((vaddr >> 21) & 0x1FF) as usize;
    let pt_idx = ((vaddr >> 12) & 0x1FF) as usize;

    let mut pml4e = PML4.entries[pml4_idx];
    if pml4e & PRESENT == 0 {
        let frame = match crate::memory::alloc_frame() {
            Some(frame) => frame,
            None => return false,
        };
        core::ptr::write_bytes(frame as *mut u8, 0, 4096);
        pml4e = frame | PRESENT | WRITABLE;
        PML4.entries[pml4_idx] = pml4e;
    }
    let pdpt = (pml4e & !0xFFFu64) as *mut PageTable;
    let mut pdpte = (*pdpt).entries[pdpt_idx];
    if pdpte & PRESENT == 0 {
        let frame = match crate::memory::alloc_frame() {
            Some(frame) => frame,
            None => return false,
        };
        core::ptr::write_bytes(frame as *mut u8, 0, 4096);
        pdpte = frame | PRESENT | WRITABLE;
        (*pdpt).entries[pdpt_idx] = pdpte;
    }
    let pd = (pdpte & !0xFFFu64) as *mut PageTable;
    let mut pde = (*pd).entries[pd_idx];
    if pde & PRESENT == 0 {
        let frame = match crate::memory::alloc_frame() {
            Some(frame) => frame,
            None => return false,
        };
        core::ptr::write_bytes(frame as *mut u8, 0, 4096);
        pde = frame | PRESENT | WRITABLE;
        (*pd).entries[pd_idx] = pde;
    }
    let pt = (pde & !0xFFFu64) as *mut PageTable;
    let mut flags = PRESENT | WRITABLE;
    if !executable {
        flags |= NX;
    }
    if !writable {
        flags &= !WRITABLE;
    }
    (*pt).entries[pt_idx] = (phys & !0xFFFu64) | flags;

    let cr3 = &PML4 as *const PageTable as u64;
    asm!("mov cr3, {}", in(reg) cr3, options(nostack, preserves_flags));
    true
}

/// Maps one 4 KiB page with user permissions, splitting a 2 MiB identity page into a
/// page table when needed. Used by the ELF loader for per-segment mappings.
pub unsafe fn map_page(vaddr: u64, phys: u64, writable: bool, executable: bool) -> bool {
    let gib = (vaddr / ONE_GIB) as usize;
    let pd_slot = ((vaddr % ONE_GIB) / PAGE_2MIB) as usize;

    PML4.entries[0] |= USER;
    PDPT.entries[gib] |= USER;

    let entry = &mut PD[gib].entries[pd_slot];
    if *entry & HUGE != 0 {
        let frame = match crate::memory::alloc_frame() {
            Some(frame) => frame,
            None => return false,
        };
        let table = frame as *mut PageTable;
        core::ptr::write_bytes(table as *mut u8, 0, 4096);

        let base = *entry & 0x000F_FFFF_FFE0_0000u64;
        let flags = (*entry & (0xFFF | NX)) | PRESENT | WRITABLE | USER;
        let mut slot = 0usize;
        while slot < 512 {
            (*table).entries[slot] = (base + slot as u64 * 4096) | flags;
            slot += 1;
        }
        *entry = frame | PRESENT | WRITABLE | USER;
    }

    let table_phys = *entry & !0xFFFu64;
    if table_phys == 0 {
        return false;
    }
    let table = table_phys as *mut PageTable;
    let slot = ((vaddr % PAGE_2MIB) / 4096) as usize;

    // Merge with any existing mapping: overlapping PT_LOAD segments share pages, and
    // permissions must be the union (executable wins over NX, writable over read-only).
    let previous = (*table).entries[slot];
    let mut flags = PRESENT | USER;
    if writable || (previous & PRESENT != 0 && previous & WRITABLE != 0) {
        flags |= WRITABLE;
    }
    let keep_executable = previous & PRESENT != 0 && previous & NX == 0;
    if !(executable || keep_executable) {
        flags |= NX;
    }
    (*table).entries[slot] = (phys & !0xFFFu64) | flags;

    // Reload CR3 instead of invlpg: this flushes the whole TLB and avoids any encoding
    // ambiguity in the per-page invalidation.
    let cr3 = &PML4 as *const PageTable as u64;
    asm!("mov cr3, {}", in(reg) cr3, options(nostack, preserves_flags));
    true
}
