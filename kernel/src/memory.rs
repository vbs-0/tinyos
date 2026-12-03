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

pub fn image_bytes() -> u64 {
    unsafe { IMAGE_BYTES }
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

    let mut index = 0usize;
    while index < map.count {
        let entry = (map.buffer as *const u8).add(index * map.descriptor_size)
            as *const MemoryDescriptor;
        let descriptor = &*entry;
        if descriptor.memory_type == EFI_CONVENTIONAL_MEMORY {
            let start = descriptor.physical_start;
            let end = start + descriptor.number_of_pages * PAGE_SIZE;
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
