#![no_std]
#![no_main]

use core::ffi::c_void;
use core::panic::PanicInfo;

mod apic;
mod elf;
mod framebuffer;
mod fs;
mod gdt;
mod interrupts;
mod memory;
mod paging;
mod pci;
mod serial;
mod syscall;
mod uefi;
mod virtio_blk;

/// UEFI application entry point. OVMF (QEMU) or real firmware loads this PE
/// from the EFI System Partition and calls `efi_main` in long mode.
#[export_name = "efi_main"]
pub extern "efiapi" fn efi_main(image: EfiHandle, system_table: *mut uefi::SystemTable) -> usize {
    serial::init();
    serial::write_str("TinyOS kernel (UEFI)\n");
    let range = unsafe { uefi::image_range(image, system_table) };
    let gop = unsafe { uefi::gop(system_table) };
    let map_key = unsafe { uefi::report_memory(system_table) };
    match map_key {
        Some(map) => {
            let exited = unsafe { uefi::exit_boot_services(system_table, image, map.map_key) };
            if exited {
                serial::write_str("boot services exited\n");
                unsafe {
                    memory::init(&map, range.0, range.1);
                    paging::init(range.0, range.1);
                    gdt::init();
                    if let Some(info) = gop {
                        framebuffer::init(info);
                        framebuffer::clear(0x0010_1420);
                        framebuffer::test_pattern();
                    }
                    interrupts::init();
                    apic::init();
                    core::arch::asm!("int3");
                    serial::write_str("int3 returned\n");
                    apic::start(100);
                    if let Some(device) = pci::find_virtio_blk() {
                        virtio_blk::read_block0(&device);
                    } else {
                        serial::write_str("virtio-blk: not found\n");
                    }
                    memory::self_test();
                }
            }
        }
        None => serial::write_str("memory: no map key; staying under firmware\n"),
    }
    serial::write_str("boot ok\n");
    match unsafe { elf::load_from_disk() } {
        Some(image) => unsafe {
            syscall::init();
            serial::write_str("elf: entering user program at ");
            serial::write_hex(image.entry);
            serial::write_str("\n");
            syscall::enter(image.entry, image.stack_top);
        },
        None => serial::write_str("elf: load failed\n"),
    }
    halt()
}

type EfiHandle = *mut c_void;

fn halt() -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) }
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    serial::write_str("PANIC\n");
    halt()
}
