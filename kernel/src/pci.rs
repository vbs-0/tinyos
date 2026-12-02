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
    find_virtio(&[0x1001, 0x1042])
}

/// Finds a virtio input device (legacy 0x1012 or modern 0x1052) on bus 0.
pub fn find_virtio_input() -> Option<PciDevice> {
    find_virtio(&[0x1012, 0x1052])
}

fn find_virtio(products: &[u16]) -> Option<PciDevice> {
    let mut device = 0u8;
    while device < 32 {
        let id = config_read32(0, device, 0, 0x00);
        let vendor = (id & 0xFFFF) as u16;
        let product = (id >> 16) as u16;
        if vendor == 0x1AF4 && products.contains(&product) {
            let bar = config_read32(0, device, 0, 0x10);
            if bar & 1 == 1 {
                let command = config_read32(0, device, 0, 0x04);
                config_write32(0, device, 0, 0x04, command | 0x5);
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
