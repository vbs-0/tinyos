//! Minimal PCI configuration-space access for virtio-pci on q35.

use core::arch::asm;

use crate::serial;

fn outl(port: u16, value: u32) {
    unsafe {
        asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack, preserves_flags));
    }
}

fn inl(port: u16) -> u32 {
    let value: u32;
    unsafe {
        asm!("in eax, dx", in("dx") port, out("eax") value, options(nomem, nostack, preserves_flags));
    }
    value
}

pub struct PciDevice {
    pub bus: u8,
    pub device: u8,
    pub function: u8,
    pub bar0: u16,
}

pub fn config_read32(bus: u8, device: u8, function: u8, offset: u8) -> u32 {
    let address = 0x8000_0000u32
        | ((bus as u32) << 16)
        | ((device as u32) << 11)
        | ((function as u32) << 8)
        | (offset as u32 & 0xFC);
    outl(0xCF8, address);
    inl(0xCFC)
}

fn config_write32(bus: u8, device: u8, function: u8, offset: u8, value: u32) {
    let address = 0x8000_0000u32
        | ((bus as u32) << 16)
        | ((device as u32) << 11)
        | ((function as u32) << 8)
        | (offset as u32 & 0xFC);
    outl(0xCF8, address);
    outl(0xCFC, value);
}

/// Finds a virtio block device (legacy 0x1001 or modern 0x1042) on bus 0.
pub fn config_read8(bus: u8, device: u8, function: u8, offset: u8) -> u8 {
    let value = config_read32(bus, device, function, offset & 0xFC);
    (value >> ((offset & 3) * 8)) as u8
}

pub fn config_read16(bus: u8, device: u8, function: u8, offset: u8) -> u16 {
    let value = config_read32(bus, device, function, offset & 0xFC);
    (value >> ((offset & 2) * 8)) as u16
}

/// Returns (bar index, offset, length) for a virtio PCI capability type:
/// 1 = common, 2 = notify, 3 = device, 4 = ISR.
pub fn find_capability(device: u8, wanted: u8) -> Option<(u8, u32, u32)> {
    let status = config_read16(0, device, 0, 0x06);
    if status & 0x10 == 0 {
        return None;
    }
    let mut pointer = config_read8(0, device, 0, 0x34) & 0xFC;
    let mut guard = 0;
    while pointer != 0 && guard < 48 {
        let id = config_read8(0, device, 0, pointer);
        if id == 0x09 && config_read8(0, device, 0, pointer + 3) == wanted {
            let bar = config_read8(0, device, 0, pointer + 4);
            let offset = config_read32(0, device, 0, pointer + 8);
            let length = config_read32(0, device, 0, pointer + 12);
            return Some((bar, offset, length));
        }
        pointer = config_read8(0, device, 0, pointer + 1) & 0xFC;
        guard += 1;
    }
    None
}

pub fn notify_multiplier(device: u8) -> u32 {
    let mut pointer = config_read8(0, device, 0, 0x34) & 0xFC;
    let mut guard = 0;
    while pointer != 0 && guard < 48 {
        if config_read8(0, device, 0, pointer) == 0x09
            && config_read8(0, device, 0, pointer + 3) == 2
        {
            return config_read32(0, device, 0, pointer + 16);
        }
        pointer = config_read8(0, device, 0, pointer + 1) & 0xFC;
        guard += 1;
    }
    0
}

/// Returns the 64-bit MMIO address of a PCI BAR.
pub fn bar_address(device: u8, bar: u8) -> Option<u64> {
    let offset = 0x10 + bar * 4;
    let raw = config_read32(0, device, 0, offset);
    let low = (raw & !0xF) as u64;
    let is_64 = (raw & 0x6) == 0x4;
    let address = if is_64 {
        (config_read32(0, device, 0, offset + 4) as u64) << 32 | low
    } else {
        low
    };
    if address == 0 {
        return None;
    }
    Some(address)
}

/// Calls isit(slot, vendor, device) for every PCI function on bus 0.
pub fn for_each(mut visit: impl FnMut(u8, u16, u16)) {
    let mut device = 0u8;
    while device < 32 {
        let id = config_read32(0, device, 0, 0x00);
        let vendor = (id & 0xFFFF) as u16;
        if vendor != 0xFFFF {
            visit(device, vendor, (id >> 16) as u16);
        }
        device += 1;
    }
}

pub fn dump_devices() {
    let mut device = 0u8;
    while device < 32 {
        let id = config_read32(0, device, 0, 0x00);
        let vendor = (id & 0xFFFF) as u16;
        if vendor != 0xFFFF {
            serial::write_str("pci ");
            serial::write_dec(device as u64);
            serial::write_str(": ");
            serial::write_hex(vendor as u64);
            serial::write_str(":");
            serial::write_hex((id >> 16) as u64);
            serial::write_str("\n");
        }
        device += 1;
    }
}

pub fn find_virtio_blk() -> Option<PciDevice> {
    find_virtio(&[0x1001, 0x1042], true)
}

/// Finds a virtio input device (legacy 0x1012 or modern 0x1052) on bus 0.
pub fn find_virtio_input() -> Option<PciDevice> {
    find_virtio(&[0x1012, 0x1052], false)
}

pub fn find_virtio_net() -> Option<PciDevice> {
    find_virtio(&[0x1000, 0x1041], false)
}
fn find_virtio(products: &[u16], require_io: bool) -> Option<PciDevice> {
    let mut device = 0u8;
    while device < 32 {
        let id = config_read32(0, device, 0, 0x00);
        let vendor = (id & 0xFFFF) as u16;
        let product = (id >> 16) as u16;
        if vendor == 0x1AF4 && products.contains(&product) {
            let bar = config_read32(0, device, 0, 0x10);
            if !require_io || bar & 1 == 1 {
                let command = config_read32(0, device, 0, 0x04);
                config_write32(0, device, 0, 0x04, command | 0x7);
                return Some(PciDevice {
                    bus: 0,
                    device,
                    function: 0,
                    bar0: (bar & 0xFFFC) as u16,
                });
            }
        }
        device += 1;
    }
    None
}



