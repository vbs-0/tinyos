#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let message = b"user elf: hello from 0x400000\n";
    unsafe {
        asm!(
            "syscall",
            in("rax") 1u64,
            in("rdi") 1u64,
            in("rsi") message.as_ptr() as u64,
            in("rdx") message.len() as u64,
            out("rcx") _,
            out("r11") _,
            options(nostack)
        );
        asm!(
            "syscall",
            in("rax") 60u64,
            in("rdi") 0u64,
            out("rcx") _,
            out("r11") _,
            options(nostack)
        );
    }
    loop {
        unsafe { asm!("hlt", options(nomem, nostack, preserves_flags)) }
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { asm!("hlt", options(nomem, nostack, preserves_flags)) }
    }
}
