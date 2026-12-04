//! Physical frame allocator over the UEFI memory map.
//!
//! A bitmap covers the first 4 GiB in 4 KiB frames. Every frame starts used; frames in
//! `EfiConventionalMemory` (type 7) are marked free, except the low 1 MiB and the loaded
//! kernel image range. The allocator is single-threaded until the scheduler exists.

use crate::serial;
use crate::uefi::{MemoryDescriptor, MemoryMap};

const PAGE_SIZE: u64 = 4096;
const MAX_FRAMES: usize = 1 << 20; // 4 GiB
const BITMAP_WORDS: usize = MAX_FRAMES / 64;
const EFI_CONVENTIONAL_MEMORY: u32 = 7;
const LOW_MEMORY_RESERVED: u64 = 0x100_0000; // first 16 MiB - user mappings low in memory must never collide with identity-mapped frame access

static mut BITMAP: [u64; BITMAP_WORDS] = [0; BITMAP_WORDS];
static mut FREE_FRAMES: u64 = 0;
static mut IMAGE_BYTES: u64 = 0;
static mut TOTAL_PAGES: u64 = 0;
static mut USER_PAGES: u64 = 0;
static mut BOOT_PAGES: u64 = 0;

pub fn image_bytes() -> u64 {
    unsafe { IMAGE_BYTES }
}

/// Conventional RAM that exists, measured from the firmware memory map at boot (not inferred from
/// the first free-frame reading, which under-reports it).
pub fn total_pages() -> u64 {
    unsafe { TOTAL_PAGES }
}

/// Frames handed out for user programs, both the boot shell and anything they map.
pub fn user_pages() -> u64 {
    unsafe { USER_PAGES }
}

/// Frames the kernel image and its own allocations own: total minus free minus user pages.
pub fn kernel_pages() -> u64 {
    unsafe { TOTAL_PAGES.saturating_sub(FREE_FRAMES).saturating_sub(USER_PAGES) }
}

/// The boot shell's resident frames: its ELF segments and 16 pages of stack.
pub fn boot_pages() -> u64 {
    unsafe { BOOT_PAGES }
}

/// Accounts `pages` frames to the boot shell.
pub unsafe fn account_boot(delta_pages: i64) {
    if delta_pages >= 0 {
        BOOT_PAGES += delta_pages as u64;
        USER_PAGES += delta_pages as u64;
    } else {
        BOOT_PAGES = BOOT_PAGES.saturating_sub((-delta_pages) as u64);
        USER_PAGES = USER_PAGES.saturating_sub((-delta_pages) as u64);
    }
}

/// Accounts `pages` frames to user programs. Called whenever the loader maps or unmaps them.
pub unsafe fn account_user(delta_pages: i64) {
    if delta_pages >= 0 {
        USER_PAGES += delta_pages as u64;
    } else {
        USER_PAGES = USER_PAGES.saturating_sub((-delta_pages) as u64);
    }
}

#[inline]
unsafe fn mark_free(frame: usize) {
    if frame < MAX_FRAMES {
        let word = frame / 64;
        let bit = 1u64 << (frame % 64);
        if BITMAP[word] & bit != 0 {
            BITMAP[word] &= !bit;
            FREE_FRAMES += 1;
        }
    }
}

#[inline]
unsafe fn mark_used(frame: usize) {
    if frame < MAX_FRAMES {
        let word = frame / 64;
        let bit = 1u64 << (frame % 64);
        if BITMAP[word] & bit == 0 {
            BITMAP[word] |= bit;
            FREE_FRAMES -= 1;
        }
    }
}

/// Initializes the bitmap from the memory map. `image_start..image_end` is the loaded
/// kernel image and is never handed out.
pub unsafe fn init(map: &MemoryMap, image_start: u64, image_end: u64) {
    IMAGE_BYTES = image_end - image_start;
    for word in BITMAP.iter_mut() {
        *word = !0u64;
    }
    FREE_FRAMES = 0;
    TOTAL_PAGES = 0;

    let mut index = 0usize;
    while index < map.count {
        let entry = (map.buffer as *const u8).add(index * map.descriptor_size)
            as *const MemoryDescriptor;
        let descriptor = &*entry;
        if descriptor.memory_type == EFI_CONVENTIONAL_MEMORY {
            let start = descriptor.physical_start;
            let end = start + descriptor.number_of_pages * PAGE_SIZE;
            if end <= (1u64 << 32) {
                TOTAL_PAGES += descriptor.number_of_pages;
            }
            let mut address = start;
            while address < end {
                let overlaps_image = address < image_end && address + PAGE_SIZE > image_start;
                if address >= LOW_MEMORY_RESERVED && !overlaps_image {
                    mark_free((address / PAGE_SIZE) as usize);
                }
                address += PAGE_SIZE;
            }
        }
        index += 1;
    }

    serial::write_str("frames total: ");
    serial::write_dec(TOTAL_PAGES);
    serial::write_str(" (");
    serial::write_dec(TOTAL_PAGES * PAGE_SIZE / (1024 * 1024));
    serial::write_str(" MiB)
");
    serial::write_str("frames free: ");
    serial::write_dec(FREE_FRAMES);
    serial::write_str(" (");
    serial::write_dec(FREE_FRAMES * PAGE_SIZE / (1024 * 1024));
    serial::write_str(" MiB)\n");
}

pub unsafe fn alloc_frame() -> Option<u64> {
    let mut word = 0usize;
    while word < BITMAP_WORDS {
        if BITMAP[word] != !0u64 {
            let mut bit = 0u32;
            while bit < 64 {
                if BITMAP[word] & (1u64 << bit) == 0 {
                    BITMAP[word] |= 1u64 << bit;
                    FREE_FRAMES -= 1;
                    return Some(((word * 64 + bit as usize) as u64) * PAGE_SIZE);
                }
                bit += 1;
            }
        }
        word += 1;
    }
    None
}

pub unsafe fn free_frame(address: u64) {
    mark_free((address / PAGE_SIZE) as usize);
}

pub unsafe fn free_frames() -> u64 {
    FREE_FRAMES
}

/// Allocates 1000 frames, checks they are distinct, frees them, and reports counters.
pub unsafe fn self_test() {
    let before = FREE_FRAMES;
    let mut frames = [0u64; 1000];
    let mut got = 0usize;
    for slot in frames.iter_mut() {
        match alloc_frame() {
            Some(frame) => {
                *slot = frame;
                got += 1;
            }
            None => break,
        }
    }

    let mut distinct = true;
    let mut i = 0usize;
    while i < got && distinct {
        let mut j = i + 1;
        while j < got {
            if frames[i] == frames[j] {
                distinct = false;
                break;
            }
            j += 1;
        }
        i += 1;
    }

    let after_alloc = FREE_FRAMES;
    let mut index = 0usize;
    while index < got {
        free_frame(frames[index]);
        index += 1;
    }
    let after_free = FREE_FRAMES;

    serial::write_str("self-test: allocated ");
    serial::write_dec(got as u64);
    serial::write_str(" frames, distinct=");
    serial::write_str(if distinct { "yes" } else { "no" });
    serial::write_str(", free before/alloc/free: ");
    serial::write_dec(before);
    serial::write_str("/");
    serial::write_dec(after_alloc);
    serial::write_str("/");
    serial::write_dec(after_free);
    serial::write_str("\n");
}

/// Allocates `count` physically contiguous frames (first fit). All RAM is identity-mapped,
/// so the returned address can be used directly as a pointer.
pub unsafe fn alloc_contiguous(count: usize) -> Option<u64> {
    if count == 0 {
        return None;
    }
    let (mut run, mut start, mut frame) = (0usize, 0usize, 0usize);
    while frame < MAX_FRAMES {
        let word = frame / 64;
        if frame % 64 == 0 && BITMAP[word] == !0u64 {
            run = 0;
            frame += 64;
            continue;
        }
        if BITMAP[word] & (1u64 << (frame % 64)) == 0 {
            if run == 0 {
                start = frame;
            }
            run += 1;
            if run == count {
                for used in start..start + count {
                    mark_used(used);
                }
                return Some(start as u64 * PAGE_SIZE);
            }
        } else {
            run = 0;
        }
        frame += 1;
    }
    None
}

pub unsafe fn free_contiguous(address: u64, count: usize) {
    for i in 0..count {
        mark_free((address / PAGE_SIZE) as usize + i);
    }
}

/// A large buffer that only holds memory while it is in use: allocated on first `get`,
/// returned to the frame allocator by `release`.
pub struct Lease {
    address: u64,
    frames: usize,
}

impl Lease {
    pub const fn none() -> Self {
        Lease { address: 0, frames: 0 }
    }

    pub unsafe fn get(&mut self, bytes: usize) -> Option<&'static mut [u8]> {
        if self.address == 0 {
            let frames = bytes.div_ceil(PAGE_SIZE as usize);
            self.address = alloc_contiguous(frames)?;
            self.frames = frames;
        }
        Some(core::slice::from_raw_parts_mut(self.address as *mut u8, bytes.min(self.frames * PAGE_SIZE as usize)))
    }

    pub unsafe fn release(&mut self) {
        if self.address != 0 {
            free_contiguous(self.address, self.frames);
            self.address = 0;
            self.frames = 0;
        }
    }
}
