//! Runs a statically linked Linux ELF (static-PIE) as a ring-3 child of the shell.
//!
//! The child shares the kernel's address space but lives in its own high virtual range
//! (load bias 0x40_0000_0000). `run` blocks until the child calls exit/exit_group or
//! faults, then unmaps everything it mapped. The Linux syscall subset needed by musl
//! programs such as busybox lives here too.

use core::arch::asm;

use crate::memory;
use crate::paging;
use crate::serial;
use crate::syscall::{stack_a_top, stack_b_top, syscall_stack_ptr};

extern "sysv64" {
    fn run_child(entry: u64, stack_top: u64) -> i64;
    fn child_return(status: i64) -> !;
}

const LOAD_BASE: u64 = 0x40_0000_0000;
const BRK_BASE: u64 = 0x41_0000_0000;
const BRK_LIMIT: u64 = 64 * 1024 * 1024;
const MMAP_BASE: u64 = 0x42_0000_0000;
const STACK_TOP: u64 = 0x43_0000_0000;
const INTERP_BASE: u64 = 0x45_0000_0000;
const STACK_PAGES: u64 = 2048;
// mmap grows upward and the user stack occupies the top of the same gigabyte. Without a
// ceiling the bump pointer eventually overlaps the live stack; a later munmap of that
// allocation then unmaps stack pages and the next push faults. Keep a guard gap as well.
const MMAP_LIMIT: u64 = STACK_TOP - STACK_PAGES * 4096 - 64 * 4096;

static mut ACTIVE: bool = false;
static mut LOAD_PAGES: u64 = 0;
static mut INTERP_PAGES: u64 = 0;
static mut BRK_CUR: u64 = BRK_BASE;
static mut BRK_MAPPED: u64 = BRK_BASE;
static mut MMAP_NEXT: u64 = MMAP_BASE;
static mut BRK_PAGES: u64 = 0;
static mut MMAP_PAGES: u64 = 0;
// Freed mmap regions, kept sorted by base and coalesced. Without reuse the bump pointer only
// ever climbs, so a process that churns large allocations (a JS engine compiling a bundle)
// exhausts the whole mmap gigabyte in a minute while physical memory is still mostly free.
static mut MMAP_FREE: [(u64, u64); 512] = [(0, 0); 512];
static mut MMAP_FREE_LEN: usize = 0;
static mut NAME: [u8; 24] = [0; 24];
static mut NAME_LEN: usize = 0;
static mut RANDOM: u64 = 0x2545_F491_4F6C_DD1D;

pub fn name() -> &'static [u8] {
    unsafe { if ACTIVE { core::slice::from_raw_parts((&raw const NAME) as *const u8, NAME_LEN) } else { &[] } }
}

pub fn active() -> bool {
    unsafe { ACTIVE }
}

/// Frames the running child has mapped: ELF segments, the program break and `mmap` ranges. The
/// stack is counted separately because it exists for the lifetime of the child.
pub fn mapped_pages() -> u64 {
    unsafe { LOAD_PAGES + INTERP_PAGES + BRK_PAGES + MMAP_PAGES }
}

unsafe fn rd16(base: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([base[at], base[at + 1]])
}
unsafe fn rd32(base: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(base[at..at + 4].try_into().unwrap())
}
unsafe fn rd64(base: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(base[at..at + 8].try_into().unwrap())
}

/// Maps (or reuses) one zeroed user page. Pages start writable so the loader can fill them.
unsafe fn user_page(vaddr: u64, writable: bool, executable: bool) -> bool {
    if let Some(entry) = paging::leaf_pte(vaddr) {
        if *entry & 1 != 0 {
            paging::allow(entry, writable, executable);
            return true;
        }
    }
    let frame = match memory::alloc_frame() {
        Some(frame) => frame,
        None => return false,
    };
    core::ptr::write_bytes(frame as *mut u8, 0, 4096);
    paging::map_4k(vaddr, frame, writable, executable, true)
}

unsafe fn map_range(vaddr: u64, length: u64, writable: bool, executable: bool) -> bool {
    let start = vaddr & !0xFFF;
    let end = (vaddr + length + 0xFFF) & !0xFFF;
    let mut page = start;
    while page < end {
        if !user_page(page, writable, executable) {
            return false;
        }
        page += 4096;
    }
    paging::flush();
    true
}

struct Loaded {
    entry: u64,
    main_entry: u64,
    phdr: u64,
    phnum: u64,
    pages: u64,
    interp: u64,
    interp_pages: u64,
}

/// Maps one ET_DYN image at `base` and returns (entry, phdr, phnum, pages).
unsafe fn map_image(elf: &[u8], base: u64) -> Result<(u64, u64, u64, u64), i64> {
    if elf.len() < 64 || &elf[0..4] != b"\x7fELF" || elf[4] != 2 || rd16(elf, 0x10) != 3 {
        return Err(-8);
    }
    let entry = rd64(elf, 0x18);
    let phoff = rd64(elf, 0x20) as usize;
    let phentsize = rd16(elf, 0x36) as usize;
    let phnum = rd16(elf, 0x38) as usize;
    let mut highest = 0u64;
    let mut phdr_vaddr = 0u64;
    let mut index = 0usize;
    while index < phnum {
        let ph = phoff + index * phentsize;
        if rd32(elf, ph) == 1 {
            let flags = rd32(elf, ph + 4);
            let offset = rd64(elf, ph + 8);
            let vaddr = rd64(elf, ph + 16) + base;
            let filesz = rd64(elf, ph + 32);
            let memsz = rd64(elf, ph + 40);
            if !map_range(vaddr, memsz, true, flags & 1 != 0) {
                return Err(-12);
            }
            core::ptr::copy_nonoverlapping(elf.as_ptr().add(offset as usize), vaddr as *mut u8, filesz as usize);
            highest = highest.max((vaddr + memsz + 0xFFF) & !0xFFF);
            if (phoff as u64) >= offset && (phoff as u64) < offset + filesz {
                phdr_vaddr = vaddr + (phoff as u64 - offset);
            }
        }
        index += 1;
    }
    index = 0;
    while index < phnum {
        let ph = phoff + index * phentsize;
        if rd32(elf, ph) == 1 && rd32(elf, ph + 4) & 2 == 0 {
            let vaddr = rd64(elf, ph + 16) + base;
            let memsz = rd64(elf, ph + 40);
            let mut page = vaddr & !0xFFF;
            while page < vaddr + memsz {
                if let Some(entry) = paging::leaf_pte(page) {
                    paging::protect_readonly(entry);
                }
                page += 4096;
            }
        }
        index += 1;
    }
    paging::flush();
    Ok((entry + base, phdr_vaddr, phnum as u64, (highest - base) / 4096))
}

unsafe fn load(elf: &[u8]) -> Result<Loaded, i64> {
    if elf.len() < 64 || &elf[0..4] != b"\x7fELF" || elf[4] != 2 {
        return Err(-8);
    }
    if rd16(elf, 0x10) != 3 || rd16(elf, 0x12) != 62 {
        serial::write_str("exec: only x86_64 ELF is supported\n");
        return Err(-8);
    }
    let (entry, phdr, phnum, pages) = map_image(elf, LOAD_BASE)?;

    // PT_INTERP: a dynamic executable needs its loader mapped as well.
    let phoff = rd64(elf, 0x20) as usize;
    let phentsize = rd16(elf, 0x36) as usize;
    let count = rd16(elf, 0x38) as usize;
    let mut interp = 0u64;
    let mut interp_pages = 0u64;
    let mut final_entry = entry;
    for index in 0..count {
        let ph = phoff + index * phentsize;
        if rd32(elf, ph) == 3 {
            let offset = rd64(elf, ph + 8) as usize;
            let size = rd64(elf, ph + 32) as usize;
            let path = core::str::from_utf8(&elf[offset..offset + size.saturating_sub(1)]).unwrap_or("");
            serial::write_str("exec: interpreter ");
            serial::write_str(path);
            serial::write_str("\n");
            let loader = match crate::fs::file_data(path) {
                Some(loader) => loader,
                None => {
                    serial::write_str("exec: interpreter missing\n");
                    return Err(-2);
                }
            };
            let (loader_entry, _, _, loader_pages) = map_image(loader, INTERP_BASE)?;
            interp = INTERP_BASE;
            interp_pages = loader_pages;
            final_entry = loader_entry;
        }
    }

    Ok(Loaded { entry: final_entry, main_entry: entry, phdr, phnum, pages, interp, interp_pages })
}

unsafe fn push_bytes(sp: &mut u64, bytes: &[u8]) -> u64 {
    *sp -= bytes.len() as u64 + 1;
    core::ptr::copy_nonoverlapping(bytes.as_ptr(), *sp as *mut u8, bytes.len());
    *((*sp + bytes.len() as u64) as *mut u8) = 0;
    *sp
}

unsafe fn build_stack(loaded: &Loaded, args: &[&[u8]]) -> Result<u64, i64> {
    if !map_range(STACK_TOP - STACK_PAGES * 4096, STACK_PAGES * 4096, true, false) {
        return Err(-12);
    }
    let mut sp = STACK_TOP - 64;
    let environment: [&[u8]; 5] = [b"PATH=/bin:/usr/bin", b"HOME=/", b"TERM=xterm", b"TERMINFO=/etc/terminfo", b"NETSURFRES=/usr/share/netsurf"];
    let mut arg_pointers = [0u64; 16];
    let mut env_pointers = [0u64; 8];
    let exec_name = push_bytes(&mut sp, args[0]);
    for (i, arg) in args.iter().enumerate().take(16) {
        arg_pointers[i] = push_bytes(&mut sp, arg);
    }
    for (i, var) in environment.iter().enumerate() {
        env_pointers[i] = push_bytes(&mut sp, var);
    }
    sp -= 16;
    RANDOM ^= RANDOM << 13;
    RANDOM ^= RANDOM >> 7;
    RANDOM ^= RANDOM << 17;
    *(sp as *mut u64) = RANDOM;
    *((sp + 8) as *mut u64) = RANDOM.rotate_left(32) ^ 0x9E37_79B9_7F4A_7C15;
    let random = sp;

    let auxv: [(u64, u64); 15] = [
        (3, loaded.phdr),
        (4, 56),
        (5, loaded.phnum),
        (6, 4096),
        (7, loaded.interp),
        (8, 0),
        (9, loaded.main_entry),
        (11, 0),
        (12, 0),
        (13, 0),
        (14, 0),
        (17, 100),
        (23, 0),
        (25, random),
        (31, exec_name),
    ];
    let count = args.len().min(16);
    let words = 1 + count + 1 + environment.len() + 1 + (auxv.len() + 1) * 2;
    sp = (sp - words as u64 * 8) & !15;
    let mut cursor = sp as *mut u64;
    let mut put = |value: u64| {
        *cursor = value;
        cursor = cursor.add(1);
    };
    put(count as u64);
    for pointer in arg_pointers.iter().take(count) {
        put(*pointer);
    }
    put(0);
    for pointer in env_pointers.iter().take(environment.len()) {
        put(*pointer);
    }
    put(0);
    for (key, value) in auxv.iter() {
        put(*key);
        put(*value);
    }
    put(0);
    put(0);
    Ok(sp)
}

/// Runs `elf` with `args` and returns the exit status (negative = could not start).
pub unsafe fn run(elf: &[u8], args: &[&[u8]]) -> i64 {
    if ACTIVE {
        return -16;
    }
    if args.is_empty() {
        return -22;
    }
    NAME_LEN = args[0].len().min(24);
    core::slice::from_raw_parts_mut((&raw mut NAME) as *mut u8, NAME_LEN).copy_from_slice(&args[0][..NAME_LEN]);
    BRK_CUR = BRK_BASE;
    BRK_MAPPED = BRK_BASE;
    MMAP_NEXT = MMAP_BASE;
    MMAP_FREE_LEN = 0;
    LOAD_PAGES = 0;
    BRK_PAGES = 0;
    MMAP_PAGES = 0;
    crate::tty::reset();
    let result = match load(elf) {
        Ok(loaded) => {
            LOAD_PAGES = loaded.pages;
            INTERP_PAGES = loaded.interp_pages;
            match build_stack(&loaded, args) {
                Ok(sp) => {
                    ACTIVE = true;
                    memory::account_user((mapped_pages() + STACK_PAGES) as i64);
                    syscall_stack_ptr = stack_b_top();
                    let status = run_child(loaded.entry, sp);
                    syscall_stack_ptr = stack_a_top();
                    ACTIVE = false;
                    status
                }
                Err(code) => code,
            }
        }
        Err(code) => code,
    };

    crate::tty::reset();
    crate::desktop::term_reset_modes();
    crate::gfx::close();
    let pages = mapped_pages() + STACK_PAGES;
    paging::unmap_free(LOAD_BASE, LOAD_PAGES);
    paging::unmap_free(INTERP_BASE, INTERP_PAGES);
    paging::unmap_free(BRK_BASE, (BRK_MAPPED - BRK_BASE) / 4096);
    paging::unmap_free(MMAP_BASE, (MMAP_NEXT - MMAP_BASE) / 4096);
    paging::unmap_free(STACK_TOP - STACK_PAGES * 4096, STACK_PAGES);
    memory::account_user(-(pages as i64));
    wrmsr(0xC000_0100, 0);
    result
}

pub unsafe fn kill(status: i64) -> ! {
    child_return(status)
}

unsafe fn wrmsr(msr: u32, value: u64) {
    asm!("wrmsr", in("ecx") msr, in("eax") value as u32, in("edx") (value >> 32) as u32, options(nomem, nostack));
}

pub unsafe fn sys_brk(request: u64) -> u64 {
    if request == 0 || request < BRK_BASE || request > BRK_BASE + BRK_LIMIT {
        return BRK_CUR;
    }
    let target = (request + 0xFFF) & !0xFFF;
    if target > BRK_MAPPED {
        if !map_range(BRK_MAPPED, target - BRK_MAPPED, true, false) {
            return BRK_CUR;
        }
        BRK_PAGES += (target - BRK_MAPPED) / 4096;
        BRK_MAPPED = target;
    }
    BRK_CUR = request;
    request
}

/// First-fit allocation from the freed-region list; falls back to the bump pointer. Returns
/// 0 when nothing can satisfy the request within the mmap arena.
unsafe fn mmap_alloc(size: u64) -> u64 {
    let mut best: Option<usize> = None;
    let mut i = 0;
    while i < MMAP_FREE_LEN {
        let (base, pages) = MMAP_FREE[i];
        if pages * 4096 >= size && (best.is_none() || pages < MMAP_FREE[best.unwrap()].1) {
            best = Some(i);
        }
        i += 1;
    }
    if let Some(slot) = best {
        let (base, pages) = MMAP_FREE[slot];
        if pages * 4096 == size {
            MMAP_FREE_LEN -= 1;
            MMAP_FREE[slot] = MMAP_FREE[MMAP_FREE_LEN];
        } else {
            MMAP_FREE[slot] = (base + size, pages - size / 4096);
        }
        return base;
    }
    if MMAP_NEXT + size > MMAP_LIMIT {
        return 0;
    }
    let base = MMAP_NEXT;
    MMAP_NEXT += size;
    base
}

/// Removes any free-list coverage of [base, base+size): required when memory is claimed by
/// a path outside the allocator (MAP_FIXED replacements, in-place mremap growth), or the
/// same address space would later be handed out twice.
unsafe fn mmap_carve(base: u64, size: u64) {
    let end = base + size;
    let mut i = 0;
    while i < MMAP_FREE_LEN {
        let (fb, fp) = MMAP_FREE[i];
        let fend = fb + fp * 4096;
        if fb >= end || fend <= base {
            i += 1;
            continue;
        }
        // Overlap: keep the non-overlapping prefix/suffix pieces.
        MMAP_FREE_LEN -= 1;
        MMAP_FREE[i] = MMAP_FREE[MMAP_FREE_LEN];
        if fb < base && MMAP_FREE_LEN < MMAP_FREE.len() {
            MMAP_FREE[MMAP_FREE_LEN] = (fb, (base - fb) / 4096);
            MMAP_FREE_LEN += 1;
        }
        if fend > end && MMAP_FREE_LEN < MMAP_FREE.len() {
            MMAP_FREE[MMAP_FREE_LEN] = (end, (fend - end) / 4096);
            MMAP_FREE_LEN += 1;
        }
        i = 0;
    }
}

/// Returns a region to the free list, coalescing with neighbours. Regions that end where the
/// bump pointer stands shrink it instead, which is what keeps a steady-state heap small.
unsafe fn mmap_release(base: u64, size: u64) {
    if base + size == MMAP_NEXT {
        MMAP_NEXT = base;
        // Newly exposed tail may join a free region that ends at the old pointer.
        let mut i = 0;
        while i < MMAP_FREE_LEN {
            let (fb, fp) = MMAP_FREE[i];
            if fb + fp * 4096 == MMAP_NEXT {
                MMAP_NEXT = fb;
                MMAP_FREE_LEN -= 1;
                MMAP_FREE[i] = MMAP_FREE[MMAP_FREE_LEN];
                i = 0;
                continue;
            }
            i += 1;
        }
        return;
    }
    // Coalesce with any adjacent region first; otherwise heavy interleaved churn fills the
    // table with neighbour fragments that can never satisfy a large request.
    let mut region = (base, size / 4096);
    let mut i = 0;
    while i < MMAP_FREE_LEN {
        let (fb, fp) = MMAP_FREE[i];
        if fb + fp * 4096 == region.0 {
            region = (fb, fp + region.1);
        } else if region.0 + region.1 * 4096 == fb {
            region = (region.0, region.1 + fp);
        } else {
            i += 1;
            continue;
        }
        MMAP_FREE_LEN -= 1;
        MMAP_FREE[i] = MMAP_FREE[MMAP_FREE_LEN];
        i = 0;
    }
    if MMAP_FREE_LEN < MMAP_FREE.len() {
        MMAP_FREE[MMAP_FREE_LEN] = region;
        MMAP_FREE_LEN += 1;
    }
}

pub unsafe fn sys_mmap(address: u64, length: u64, prot: u64, flags: u64, fd: u64, offset: u64) -> i64 {
    if length == 0 {
        return -22;
    }
    let size = (length + 0xFFF) & !0xFFF;
    let base = if flags & 0x10 != 0 && address >= MMAP_BASE && address < MMAP_LIMIT && address + size <= MMAP_LIMIT {
        address & !0xFFF
    } else if flags & 0x10 != 0 {
        return -12;
    } else {
        let base = mmap_alloc(size);
        if base == 0 {
            return -12;
        }
        base
    };
    if flags & 0x10 != 0 {
        mmap_carve(base, size);
    }
    let mut fresh = 0u64;
    let mut probe = base;
    while probe < base + size {
        if !page_present(probe) {
            fresh += 1;
        }
        probe += 4096;
    }
    let mapped = map_range(base, size, true, prot & 4 != 0);
    if !mapped {
        return -12;
    }
    MMAP_PAGES += fresh;
    if flags & 0x10 != 0 {
        // MAP_FIXED replaces whatever was there, so the range starts zeroed (musl maps a
        // library's .bss this way over memory it reserved earlier).
        core::ptr::write_bytes(base as *mut u8, 0, size as usize);
    }
    if flags & 0x20 == 0 {
        if let Some(data) = crate::fs::fd_data(fd as usize) {
            let start = offset as usize;
            if start < data.len() {
                let count = (data.len() - start).min(size as usize);
                core::ptr::copy_nonoverlapping(data.as_ptr().add(start), base as *mut u8, count);
            }
        }
    }
    base as i64
}

unsafe fn page_present(address: u64) -> bool {
    paging::leaf_pte(address).map_or(false, |entry| *entry & 1 != 0)
}

/// mremap(old_address, old_size, new_size, flags) with Linux semantics: the old range must
/// be mapped (EFAULT otherwise); growing succeeds in place only when the following pages
/// are free (ENOMEM otherwise) unless MREMAP_MAYMOVE, in which case it moves. musl probes
/// the stack size by relying on exactly these errors.
pub unsafe fn sys_mremap(old_address: u64, old_size: u64, new_size: u64, flags: u64) -> i64 {
    if old_address & 0xFFF != 0 || old_size == 0 || new_size == 0 {
        return -22;
    }
    if !page_present(old_address) {
        return -14;
    }
    let old_pages = (old_size + 0xFFF) / 4096;
    let new_pages = (new_size + 0xFFF) / 4096;
    if new_pages <= old_pages {
        return old_address as i64;
    }
    let mut page = old_pages;
    let mut free_after = true;
    while page < new_pages {
        if page_present(old_address + page * 4096) {
            free_after = false;
            break;
        }
        page += 1;
    }
    if free_after && old_address >= MMAP_BASE && old_address + new_pages * 4096 <= MMAP_LIMIT {
        mmap_carve(old_address + old_pages * 4096, (new_pages - old_pages) * 4096);
        if !map_range(old_address + old_pages * 4096, (new_pages - old_pages) * 4096, true, false) {
            return -12;
        }
        // The mapping now ends above where the bump pointer last stood. Without this the
        // next mmap would be placed inside this one and silently remap its pages, which
        // corrupts whatever the grown buffer holds (musl's realloc hits this on big Vecs).
        MMAP_PAGES += new_pages - old_pages;
        MMAP_NEXT = MMAP_NEXT.max(old_address + new_pages * 4096);
        return old_address as i64;
    }
    if flags & 1 == 0 || old_address < MMAP_BASE || old_address >= MMAP_LIMIT {
        return -12;
    }
    let size = new_pages * 4096;
    let base = mmap_alloc(size);
    if base == 0 {
        return -12;
    }
    if !map_range(base, size, true, false) {
        return -12;
    }
    core::ptr::copy_nonoverlapping(old_address as *const u8, base as *mut u8, (old_pages * 4096) as usize);
    paging::unmap_free(old_address, old_pages);
    MMAP_PAGES = MMAP_PAGES.saturating_sub(old_pages).saturating_add(new_pages);
    mmap_release(old_address, old_pages * 4096);
    base as i64
}

pub unsafe fn sys_munmap(address: u64, length: u64) -> i64 {
    if address >= MMAP_BASE && address + length <= MMAP_LIMIT && address & 0xFFF == 0 {
        let pages = (length + 0xFFF) / 4096;
        let mut present = 0u64;
        let mut page = 0;
        while page < pages {
            if page_present(address + page * 4096) {
                present += 1;
            }
            page += 1;
        }
        paging::unmap_free(address, pages);
        MMAP_PAGES = MMAP_PAGES.saturating_sub(present);
        if present == pages {
            mmap_release(address, pages * 4096);
        }
    }
    0
}

pub unsafe fn sys_arch_prctl(code: u64, value: u64) -> i64 {
    match code {
        0x1002 => {
            wrmsr(0xC000_0100, value);
            0
        }
        _ => -22,
    }
}

pub unsafe fn sys_uname(buffer: *mut u8) -> i64 {
    core::ptr::write_bytes(buffer, 0, 65 * 6);
    for (i, field) in [&b"Linux"[..], b"tinyos", b"6.0.0-tinyos", b"#1", b"x86_64", b"(none)"].iter().enumerate() {
        core::ptr::copy_nonoverlapping(field.as_ptr(), buffer.add(i * 65), field.len());
    }
    0
}

pub unsafe fn sys_random(buffer: *mut u8, length: usize) -> i64 {
    let mut i = 0usize;
    while i < length {
        RANDOM ^= RANDOM << 13;
        RANDOM ^= RANDOM >> 7;
        RANDOM ^= RANDOM << 17;
        *buffer.add(i) = RANDOM as u8;
        i += 1;
    }
    length as i64
}
