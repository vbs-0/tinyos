#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;

fn syscall3(number: u64, arg1: u64, arg2: u64, arg3: u64) -> u64 {
    let result: u64;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") number => result,
            in("rdi") arg1,
            in("rsi") arg2,
            in("rdx") arg3,
            out("rcx") _,
            out("r11") _,
            options(nostack)
        );
    }
    result
}

fn write(bytes: &[u8]) {
    syscall3(1, 1, bytes.as_ptr() as u64, bytes.len() as u64);
}

fn read_line(buffer: &mut [u8]) -> usize {
    syscall3(0, 0, buffer.as_mut_ptr() as u64, buffer.len() as u64) as usize
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut buffer = [0u8; 128];
    write(b"TinyOS user shell\n");

    loop {
        write(b"tinyos> ");
        let count = read_line(&mut buffer);
        if count == 0 {
            continue;
        }

        let line = &buffer[..count];
        let trimmed = if line.ends_with(b"\n") {
            &line[..line.len() - 1]
        } else {
            line
        };

        if trimmed == b"exit" {
            write(b"[bye]\n");
            break;
        }
        if trimmed == b"help" {
            write(b"[help] commands: help, exit\n");
            continue;
        }

        write(b"[cmd:");
        write(trimmed);
        write(b"]\n");
    }

    syscall3(60, 0, 0, 0);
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
