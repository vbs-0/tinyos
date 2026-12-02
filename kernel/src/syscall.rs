//! SYSCALL/SYSRET setup, entry stub and the first syscall table.
//!
//! Linux-compatible numbers: 1 write, 39 getpid, 60 exit. The entry stub returns with
//! `iretq` so it works from ring 0 and ring 3; `sysret` becomes a fast path later.

use core::arch::{asm, global_asm};

use crate::fs;
use crate::serial;

global_asm!(include_str!("syscall.s"));

static mut PATH_BUFFER: [u8; 128] = [0; 128];
use crate::apk::{BLOB, BLOB_LEN, BLOB_SIZE};

unsafe fn read_path(pointer: *const u8) -> Option<&'static str> {
    let mut length = 0usize;
    while length < 127 {
        let byte = core::ptr::read_volatile(pointer.add(length));
        PATH_BUFFER[length] = byte;
        if byte == 0 {
            break;
        }
        length += 1;
    }
    PATH_BUFFER[length] = 0;
    core::str::from_utf8(&PATH_BUFFER[..length]).ok()
}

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
            // read(fd, buf, len): fd 0 is serial, fd >= 3 is a ramfs file.
            if arg1 == 0 {
                let buffer = arg2 as *mut u8;
                let length = arg3 as usize;
                let mut count = 0usize;
                while count < length {
                    unsafe { crate::virtio_input::poll() };
                    let byte = match unsafe { crate::keyboard::read_byte() } {
                        Some(byte) => Some(byte),
                        None => serial::read_byte(),
                    };
                    match byte {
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
            } else {
                unsafe { fs::read(arg1 as usize, arg2 as *mut u8, arg3 as usize) as u64 }
            }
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
            unsafe {
                let bytes = core::slice::from_raw_parts(pointer, length);
                crate::gui::console_write(bytes);
            }
            arg3
        }
        3 => unsafe { fs::close(arg1 as usize) as u64 },
        39 => 1, // getpid
        60 => {
            serial::write_str("ring3: exit syscall\n");
            loop {
                unsafe { asm!("hlt", options(nomem, nostack, preserves_flags)) }
            }
        }
        217 => unsafe {
            fs::getdents(arg1 as usize, arg2 as *mut u8, arg3 as usize) as u64
        },
        257 => {
            // openat(AT_FDCWD, path, flags)
            match unsafe { read_path(arg2 as *const u8) } {
                Some(path) => unsafe { fs::open(path) as u64 },
                None => (-2i64) as u64,
            }
        }
        500 => unsafe { fs::processes(arg1 as *mut u8, arg2 as usize) as u64 },
        501 => unsafe { fs::package_list(arg1 as *mut u8, arg2 as usize) as u64 },
        502 => match unsafe { read_path(arg1 as *const u8) } {
            Some(name) => unsafe { fs::package_install(name) as u64 },
            None => (-2i64) as u64,
        },
        503 => match unsafe { read_path(arg1 as *const u8) } {
            Some(name) => unsafe { fs::package_remove(name) as u64 },
            None => (-2i64) as u64,
        },
        504 => match unsafe { read_path(arg1 as *const u8) } {
            Some(url) => {
                let url = url.strip_prefix("http://").unwrap_or(url);
                let (host, path) = match url.find('/') {
                    Some(i) => (&url[..i], &url[i..]),
                    None => (url, "/"),
                };
                let blob = unsafe { core::slice::from_raw_parts_mut((&raw mut BLOB) as *mut u8, BLOB_SIZE) };
                match unsafe { crate::net::get(host, path, blob) } {
                    Ok((status, length)) => {
                        unsafe { BLOB_LEN = length };
                        ((status as u64) << 32) | length as u64
                    }
                    Err(reason) => {
                        serial::write_str("net: ");
                        serial::write_str(reason);
                        serial::write_str("\n");
                        (-5i64) as u64
                    }
                }
            }
            None => (-2i64) as u64,
        },
        505 => unsafe {
            let offset = arg1 as usize;
            if offset >= BLOB_LEN {
                0
            } else {
                let count = (arg3 as usize).min(BLOB_LEN - offset);
                core::ptr::copy_nonoverlapping((&raw const BLOB as *const u8).add(offset), arg2 as *mut u8, count);
                count as u64
            }
        },
        506 => unsafe {
            match crate::apk::update("dl-cdn.alpinelinux.org", "/alpine/latest-stable/main/x86_64/APKINDEX.tar.gz") {
                Ok(count) => count as u64,
                Err(reason) => {
                    serial::write_str("apk: ");
                    serial::write_str(reason);
                    serial::write_str("\n");
                    (-5i64) as u64
                }
            }
        },
        507 => match unsafe { read_path(arg1 as *const u8) } {
            Some(term) => unsafe {
                let out = core::slice::from_raw_parts_mut(arg2 as *mut u8, arg3 as usize);
                crate::apk::search(term.as_bytes(), out) as u64
            },
            None => (-2i64) as u64,
        },
        _ => (-38i64) as u64, // ENOSYS
    }
}




