//! ELF64 loader for user programs stored on the data disk.
//!
//! Disk layout: sector 0 holds `TINYOS2\0`, the ELF start sector (u64 at offset 8) and
//! the ELF size (u64 at offset 16). The ELF itself starts at sector 8.

use crate::memory;
use crate::paging;
use crate::pci;
use crate::serial;
use crate::virtio_blk;

const ELF_BUF_BYTES: usize = 264192;
const PT_LOAD: u32 = 1;
const USER_STACK_BASE: u64 = 0x7FFF_0000;
const USER_STACK_PAGES: u64 = 16;

static mut ELF_BUF: [u8; ELF_BUF_BYTES] = [0; ELF_BUF_BYTES];

pub struct UserImage {
    pub entry: u64,
    pub stack_top: u64,
}

unsafe fn read_sector(sector: u64, out: *mut u8) -> bool {
    if crate::pv::present() {
        crate::pv::read_sector(sector, out)
    } else {
        virtio_blk::read_sector(sector, out)
    }
}

pub unsafe fn load_from_disk() -> Option<UserImage> {
    if !crate::pv::present() {
        let device = pci::find_virtio_blk()?;
        if !virtio_blk::init(&device) {
            return None;
        }
    }

    let mut header = [0u8; 512];
    if !read_sector(0, header.as_mut_ptr()) {
        return None;
    }
    if &header[0..7] != b"TINYOS2" {
        serial::write_str("elf: bad disk magic\n");
        return None;
    }

    let sector = u64::from_le_bytes(header[8..16].try_into().ok()?);
    let size = u64::from_le_bytes(header[16..24].try_into().ok()?) as usize;
    if size == 0 || size > ELF_BUF_BYTES - 512 {
        serial::write_str("elf: bad size\n");
        return None;
    }

    let mut offset = 0usize;
    let mut current = sector;
    while offset < size {
        if !read_sector(current, ELF_BUF.as_mut_ptr().add(offset)) {
            return None;
        }
        offset += 512;
        current += 1;
    }

    serial::write_str("elf: ");
    serial::write_dec(size as u64);
    serial::write_str(" bytes from sector ");
    serial::write_dec(sector);
    serial::write_str("\n");

    parse(ELF_BUF.as_ptr(), size)
}

unsafe fn read_u16(base: *const u8, offset: usize) -> u16 {
    core::ptr::read_unaligned(base.add(offset) as *const u16)
}

unsafe fn read_u32(base: *const u8, offset: usize) -> u32 {
    core::ptr::read_unaligned(base.add(offset) as *const u32)
}

unsafe fn read_u64(base: *const u8, offset: usize) -> u64 {
    core::ptr::read_unaligned(base.add(offset) as *const u64)
}

unsafe fn parse(base: *const u8, size: usize) -> Option<UserImage> {
    if size < 64 || core::slice::from_raw_parts(base, 4) != b"\x7fELF" {
        serial::write_str("elf: not an ELF, first bytes:");
        let mut i = 0usize;
        while i < 8 {
            serial::write_str(" ");
            serial::write_hex(*base.add(i) as u64);
            i += 1;
        }
        serial::write_str("\n");
        return None;
    }
    if *base.add(4) != 2 {
        serial::write_str("elf: not 64-bit\n");
        return None;
    }
    let e_type = read_u16(base, 0x10);
    let e_machine = read_u16(base, 0x12);
    // 2 = ET_EXEC, 3 = ET_DYN (Rust emits PIE by default).
    if (e_type != 2 && e_type != 3) || e_machine != 62 {
        serial::write_str("elf: unsupported type/machine\n");
        return None;
    }

    let entry = read_u64(base, 0x18);
    let phoff = read_u64(base, 0x20);
    let phentsize = read_u16(base, 0x36) as usize;
    let phnum = read_u16(base, 0x38) as usize;

    let mut index = 0usize;
    while index < phnum {
        let ph = base.add(phoff as usize + index * phentsize);
        if read_u32(ph, 0) == PT_LOAD {
            let flags = read_u32(ph, 4);
            let file_offset = read_u64(ph, 8);
            let vaddr = read_u64(ph, 16);
            let filesz = read_u64(ph, 32);
            let memsz = read_u64(ph, 40);
            if !map_segment(base, file_offset, vaddr, filesz, memsz, flags) {
                return None;
            }
        }
        index += 1;
    }

    let mut page = 0u64;
    while page < USER_STACK_PAGES {
        let frame = memory::alloc_frame()?;
        core::ptr::write_bytes(frame as *mut u8, 0, 4096);
        if !paging::map_page(USER_STACK_BASE + page * 4096, frame, true, false) {
            return None;
        }
        page += 1;
    }

    Some(UserImage {
        entry,
        stack_top: USER_STACK_BASE + USER_STACK_PAGES * 4096,
    })
}

unsafe fn map_segment(
    base: *const u8,
    file_offset: u64,
    vaddr: u64,
    filesz: u64,
    memsz: u64,
    flags: u32,
) -> bool {
    let writable = flags & 2 != 0;
    let executable = flags & 1 != 0;
    let start = vaddr & !0xFFF;
    let end = (vaddr + memsz + 0xFFF) & !0xFFF;

    let mut page = start;
    while page < end {
        // Reuse an existing mapping (identity page or an earlier overlapping segment).
        let existing = paging::translate(page);
        let (frame, existing_writable, existing_executable) = match existing {
            Some((physical, writable, executable)) => (physical, writable, executable),
            None => {
                let frame = match memory::alloc_frame() {
                    Some(frame) => frame,
                    None => return false,
                };
                core::ptr::write_bytes(frame as *mut u8, 0, 4096);
                (frame, false, false)
            }
        };

        // Segment data can start mid-page (vaddr is not always page-aligned).
        let in_page = if page == start {
            (vaddr - start) as usize
        } else {
            0
        };
        let segment_offset = page + in_page as u64 - vaddr;
        if segment_offset < filesz {
            let copy_len = core::cmp::min(
                4096 - in_page,
                (filesz - segment_offset) as usize,
            );
            let source = base.add(file_offset as usize + segment_offset as usize);
            core::ptr::copy_nonoverlapping(
                source,
                (frame as *mut u8).add(in_page),
                copy_len,
            );
        }

        if !paging::map_page(
            page,
            frame,
            writable || existing_writable,
            executable || existing_executable,
        ) {
            return false;
        }
        page += 4096;
    }
    true
}
