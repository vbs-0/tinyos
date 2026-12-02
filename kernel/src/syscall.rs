//! SYSCALL/SYSRET setup, entry stub and the first syscall table.
//!
//! Linux-compatible numbers: 1 write, 39 getpid, 60 exit. The entry stub returns with
//! `iretq` so it works from ring 0 and ring 3; `sysret` becomes a fast path later.

use core::arch::{asm, global_asm};

use crate::serial;

global_asm!(include_str!("syscall.s"));

const EFER: u32 = 0xC000_0080;
const STAR: u32 = 0xC000_0081;
const LSTAR: u32 = 0xC000_0082;
const SFMASK: u32 = 0xC000_0084;

extern "sysv64" {
    fn syscall_entry();
    fn enter_user(entry: u64, stack_top: u64);
}

unsafe fn rdmsr(msr: u32) -> u64 {
    let low: u32;
    let high: u32;
    asm!("rdmsr", in("ecx") msr, out("eax") low, out("edx") high, options(nomem, nostack));
    ((high as u64) << 32) | low as u64
}

unsafe fn wrmsr(msr: u32, value: u64) {
    asm!(
        "wrmsr",
        in("ecx") msr,
        in("eax") value as u32,
        in("edx") (value >> 32) as u32,
        options(nomem, nostack)
    );
}

pub unsafe fn init() {
    let efer = rdmsr(EFER);
    wrmsr(EFER, efer | 1); // SYSCALL enable

    // SYSCALL: CS = 0x08, SS = 0x10. SYSRET: CS = 0x23, SS = 0x1B.
    wrmsr(STAR, (0x10u64 << 48) | (0x08u64 << 32));
    wrmsr(LSTAR, syscall_entry as usize as u64);
    wrmsr(SFMASK, 0x200); // clear IF on entry

    serial::write_str("syscall: MSRs configured\n");
}

pub unsafe fn enter(entry: u64, stack_top: u64) {
    enter_user(entry, stack_top);
}

#[no_mangle]
pub extern "sysv64" fn syscall_dispatch(number: u64, arg1: u64, arg2: u64, arg3: u64) -> u64 {
    match number {
        0 => {
            // read(0, buf, len): blocking serial input, echoes bytes.
            if arg1 != 0 {
                return (-9i64) as u64; // EBADF
            }
            let buffer = arg2 as *mut u8;
            let length = arg3 as usize;
            let mut count = 0usize;
            while count < length {
                match serial::read_byte() {
                    Some(byte) => {
                        unsafe { core::ptr::write_volatile(buffer.add(count), byte) };
                        serial::write_byte(byte);
                        count += 1;
                        if byte == b'\n' {
                            break;
                        }
                    }
                    None => unsafe { asm!("pause", options(nomem, nostack)) },
                }
            }
            count as u64
        }
        1 => {
            // write(fd, buf, len)
            let pointer = arg2 as *const u8;
            let length = (arg3 as usize).min(4096);
            let mut index = 0usize;
            while index < length {
                serial::write_byte(unsafe { *pointer.add(index) });
                index += 1;
            }
            arg3
        }
        39 => 1, // getpid
        60 => {
            serial::write_str("ring3: exit syscall\n");
            loop {
                unsafe { asm!("hlt", options(nomem, nostack, preserves_flags)) }
            }
        }
        _ => (-38i64) as u64, // ENOSYS
    }
}
