#![no_std]
#![no_main]

use core::ffi::c_void;
use core::panic::PanicInfo;

mod apic;
mod elf;
mod framebuffer;
mod fs;
mod gdt;
mod desktop;
mod interrupts;
mod keyboard;
mod memory;
mod paging;
mod persist;
mod pipe;
mod pci;
mod proc;
mod serial;
mod syscall;
mod uefi;
mod virtio_blk;
mod virtio_input;
mod apk;
mod direct;
mod pv;
mod exec;
mod net;
mod sock;
mod tty;
mod gfx;
mod rtc;
mod virtio_net;

/// UEFI application entry point. OVMF (QEMU) or real firmware loads this PE
/// from the EFI System Partition and calls `efi_main` in long mode.
#[export_name = "efi_main"]
pub extern "efiapi" fn efi_main(image: EfiHandle, system_table: *mut uefi::SystemTable) -> usize {
    serial::init();
    if system_table.is_null() {
        return direct_boot(image as *const direct::BootInfo);
    }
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
                        desktop::init(info);
                    }
                    interrupts::init();
                    keyboard::init_polled();
                    apic::init();
                    core::arch::asm!("int3");
                    serial::write_str("int3 returned\n");
                    apic::start(100);
                    if let Some(device) = pci::find_virtio_blk() {
                        virtio_blk::read_block0(&device);
                    } else {
                        serial::write_str("virtio-blk: not found\n");
                    }
                    if let Some(device) = pci::find_virtio_input() {
                        virtio_input::init(&device);
                    }
                    if let Some(device) = pci::find_virtio_net() {
                        if virtio_net::init(&device) {
                            net::init();
                        }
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
            persist::replay();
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

fn direct_boot(info: *const direct::BootInfo) -> usize {
    serial::write_str("TinyOS kernel (direct boot)\n");
    let (map, gop, range, apic_hz) = match unsafe { direct::parse(info) } {
        Some(parsed) => parsed,
        None => {
            serial::write_str("direct: bad boot info\n");
            halt()
        }
    };
    unsafe {
        memory::init(&map, range.0, range.1);
        paging::init(range.0, range.1);
        gdt::init();
        framebuffer::init(gop);
        desktop::init(gop);
        interrupts::init();
        apic::init();
        apic::set_frequency(apic_hz);
        core::arch::asm!("int3");
        serial::write_str("int3 returned\n");
        apic::start(100);
        if pv::present() {
            net::init_host();
        }
        memory::self_test();
    }
    serial::write_str("boot ok\n");
    match unsafe { elf::load_from_disk() } {
        Some(image) => unsafe {
            persist::replay();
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





