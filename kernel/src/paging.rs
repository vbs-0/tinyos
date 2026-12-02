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

unsafe fn next_table(entry: *mut u64, user: bool) -> Option<*mut PageTable> {
    let mut value = *entry;
    if value & PRESENT == 0 {
        let frame = crate::memory::alloc_frame()?;
        core::ptr::write_bytes(frame as *mut u8, 0, 4096);
        value = frame | PRESENT | WRITABLE;
    } else if value & HUGE != 0 {
        // Split a 2 MiB page into 512 4 KiB entries before descending.
        let frame = crate::memory::alloc_frame()?;
        let table = frame as *mut PageTable;
        let base = value & 0x000F_FFFF_FFE0_0000u64;
        let flags = (value & (0xFFF | NX | USER)) | PRESENT | WRITABLE;
        let mut slot = 0usize;
        while slot < 512 {
            (*table).entries[slot] = (base + slot as u64 * 4096) | flags;
            slot += 1;
        }
        value = frame | PRESENT | WRITABLE;
    }
    if user {
        value |= USER;
    }
    *entry = value;
    Some((value & 0x000F_FFFF_FFFF_F000u64) as *mut PageTable)
}

/// Maps one 4 KiB page at any canonical address, allocating PML4/PDPT/PD/PT levels as
/// needed. No TLB flush; callers batch and call `flush`.
pub unsafe fn map_4k(vaddr: u64, phys: u64, writable: bool, executable: bool, user: bool) -> bool {
    let pml4_idx = ((vaddr >> 39) & 0x1FF) as usize;
    let pdpt_idx = ((vaddr >> 30) & 0x1FF) as usize;
    let pd_idx = ((vaddr >> 21) & 0x1FF) as usize;
    let pt_idx = ((vaddr >> 12) & 0x1FF) as usize;
    let pdpt = match next_table(&raw mut PML4.entries[pml4_idx], user) {
        Some(table) => table,
        None => return false,
    };
    let pd = match next_table(&raw mut (*pdpt).entries[pdpt_idx], user) {
        Some(table) => table,
        None => return false,
    };
    let pt = match next_table(&raw mut (*pd).entries[pd_idx], user) {
        Some(table) => table,
        None => return false,
    };
    let mut flags = PRESENT;
    if writable {
        flags |= WRITABLE;
    }
    if !executable {
        flags |= NX;
    }
    if user {
        flags |= USER;
    }
    (*pt).entries[pt_idx] = (phys & !0xFFFu64) | flags;
    true
}

/// Returns a pointer to the 4 KiB leaf entry for `vaddr`, if every level is present.
pub unsafe fn leaf_pte(vaddr: u64) -> Option<*mut u64> {
    let pml4e = PML4.entries[((vaddr >> 39) & 0x1FF) as usize];
    if pml4e & PRESENT == 0 {
        return None;
    }
    let pdpt = (pml4e & 0x000F_FFFF_FFFF_F000u64) as *mut PageTable;
    let pdpte = (*pdpt).entries[((vaddr >> 30) & 0x1FF) as usize];
    if pdpte & PRESENT == 0 || pdpte & HUGE != 0 {
        return None;
    }
    let pd = (pdpte & 0x000F_FFFF_FFFF_F000u64) as *mut PageTable;
    let pde = (*pd).entries[((vaddr >> 21) & 0x1FF) as usize];
    if pde & PRESENT == 0 || pde & HUGE != 0 {
        return None;
    }
    let pt = (pde & 0x000F_FFFF_FFFF_F000u64) as *mut PageTable;
    Some(&raw mut (*pt).entries[((vaddr >> 12) & 0x1FF) as usize])
}

/// Raises permissions on an existing leaf entry (never lowers them).
pub unsafe fn allow(entry: *mut u64, writable: bool, executable: bool) {
    if writable {
        *entry |= WRITABLE;
    }
    if executable {
        *entry &= !NX;
    }
}

pub unsafe fn protect_readonly(entry: *mut u64) {
    *entry &= !WRITABLE;
}

pub unsafe fn flush() {
    let cr3 = &PML4 as *const PageTable as u64;
    asm!("mov cr3, {}", in(reg) cr3, options(nostack, preserves_flags));
}

/// Maps one kernel-only 4 KiB page (device MMIO above 4 GiB) and flushes.
pub unsafe fn map_high(vaddr: u64, phys: u64, writable: bool, executable: bool) -> bool {
    let ok = map_4k(vaddr, phys, writable, executable, false);
    flush();
    ok
}

/// Unmaps `pages` pages starting at `vaddr` and returns their frames to the allocator.
pub unsafe fn unmap_free(vaddr: u64, pages: u64) {
    let mut page = 0u64;
    while page < pages {
        if let Some(entry) = leaf_pte(vaddr + page * 4096) {
            if *entry & PRESENT != 0 {
                crate::memory::free_frame(*entry & 0x000F_FFFF_FFFF_F000u64);
                *entry = 0;
            }
        }
        page += 1;
    }
    flush();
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


