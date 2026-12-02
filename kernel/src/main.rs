#![no_std]
#![no_main]

use core::ffi::c_void;
use core::panic::PanicInfo;

mod apic;
mod framebuffer;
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
    unsafe {
        paging::make_user_region(range.0, range.1);
        syscall::init();
        let stack_top = USER_STACK.0.as_ptr() as u64 + USER_STACK.0.len() as u64;
        serial::write_str("ring3: entering user mode\n");
        syscall::enter(user_program as usize as u64, stack_top);
    }
    halt()
}

#[repr(align(16))]
struct UserStack([u8; 16384]);
static mut USER_STACK: UserStack = UserStack([0; 16384]);

#[no_mangle]
pub extern "sysv64" fn user_program() -> ! {
    let message = b"hello from ring 3\n";
    unsafe {
        core::arch::asm!(
            "syscall",
            in("rax") 1u64,
            in("rdi") 1u64,
            in("rsi") message.as_ptr() as u64,
            in("rdx") message.len() as u64,
            out("rcx") _,
            out("r11") _,
            options(nostack)
        );
        core::arch::asm!(
            "syscall",
            in("rax") 60u64,
            in("rdi") 0u64,
            out("rcx") _,
            out("r11") _,
            options(nostack)
        );
    }
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) }
    }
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
