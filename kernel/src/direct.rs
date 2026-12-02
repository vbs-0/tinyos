//! Direct boot path used by the TinyOS Windows emulator (no UEFI firmware).
//!
//! The emulator loads this same PE image, builds identity page tables and a boot stack,
//! and jumps to `efi_main` with a null system table and RCX pointing at a `BootInfo`.

use crate::uefi::{GopInfo, MemoryDescriptor, MemoryMap};

pub const MAGIC: u64 = u64::from_le_bytes(*b"TNYBOOT1");

#[repr(C)]
pub struct BootInfo {
    pub magic: u64,
    pub fb_base: u64,
    pub fb_width: u32,
    pub fb_height: u32,
    pub fb_stride: u32,
    pub fb_format: u32,
    pub mem_ptr: u64,
    pub mem_count: u32,
    pub mem_desc_size: u32,
    pub image_start: u64,
    pub image_end: u64,
    pub apic_hz: u64,
    pub flags: u32,
    pub pad: u32,
}

pub unsafe fn parse(info: *const BootInfo) -> Option<(MemoryMap, GopInfo, (u64, u64), u64)> {
    if info.is_null() || (*info).magic != MAGIC {
        return None;
    }
    let info = &*info;
    let map = MemoryMap {
        buffer: info.mem_ptr as *const MemoryDescriptor,
        count: info.mem_count as usize,
        descriptor_size: info.mem_desc_size as usize,
        map_key: 0,
    };
    let gop = GopInfo {
        base: info.fb_base,
        size: info.fb_stride as u64 * info.fb_height as u64 * 4,
        width: info.fb_width,
        height: info.fb_height,
        stride: info.fb_stride,
        format: info.fb_format,
    };
    crate::pv::set_present(info.flags & 1 != 0);
    Some((map, gop, (info.image_start, info.image_end), info.apic_hz))
}