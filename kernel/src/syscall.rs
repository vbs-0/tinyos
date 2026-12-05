//! SYSCALL/SYSRET setup, entry stub and the first syscall table.
//!
//! Linux-compatible numbers: 1 write, 39 getpid, 60 exit. The entry stub returns with
//! `iretq` so it works from ring 0 and ring 3; `sysret` becomes a fast path later.

use core::arch::{asm, global_asm};

use crate::apk::{blob, BLOB_LEN};
use crate::{fs, serial, tty};

global_asm!(include_str!("syscall.s"));

pub const STACK_BYTES: usize = 512 * 1024;

extern "C" {
    pub static mut syscall_arg6: u64;
}

#[no_mangle]
pub static mut syscall_stack_ptr: u64 = 0;
pub static mut STACK_A: [u8; STACK_BYTES] = [0; STACK_BYTES];
pub static mut STACK_B: [u8; STACK_BYTES] = [0; STACK_BYTES];

pub fn stack_a_top() -> u64 {
    unsafe { (&raw const STACK_A) as u64 + STACK_BYTES as u64 }
}

pub fn stack_b_top() -> u64 {
    unsafe { (&raw const STACK_B) as u64 + STACK_BYTES as u64 }
}

static mut PATH_BUFFER: [u8; 2048] = [0; 2048];

unsafe fn read_path(pointer: *const u8) -> Option<&'static str> {
    if pointer.is_null() {
        return None;
    }
    let mut length = 0usize;
    while length < 2047 {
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
    syscall_stack_ptr = stack_a_top();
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

unsafe fn do_write(pointer: *const u8, length: usize) -> usize {
    let mut done = 0usize;
    while done < length {
        let chunk = (length - done).min(4096);
        let bytes = core::slice::from_raw_parts(pointer.add(done), chunk);
        for byte in bytes {
            serial::write_byte(*byte);
        }
        crate::desktop::term_write(bytes);
        done += chunk;
    }
    length
}

unsafe fn write_fd(fd: u64, pointer: *const u8, length: usize) -> i64 {
    if crate::sock::is_sock(fd) {
        return crate::sock::sendto(fd, pointer, length, core::ptr::null(), 0);
    }
    if length == 0 {
        return 0;
    }
    if fd == 1 && crate::pipe::capturing() {
        return crate::pipe::write(core::slice::from_raw_parts(pointer, length)) as i64;
    }
    if tty::is_terminal(fd) {
        return do_write(pointer, length) as i64;
    }
    -9
}

/// musl's ttyname() resolves /proc/self/fd/N, then checks the target's inode against fstat.
unsafe fn readlink(path: *const u8, buffer: *mut u8, length: usize) -> i64 {
    let terminal_link = read_path(path)
        .and_then(|path| path.strip_prefix("/proc/self/fd/"))
        .and_then(|fd| fd.parse::<u64>().ok())
        .is_some_and(|fd| tty::is_terminal(fd));
    if !terminal_link {
        return match read_path(path) {
            Some(text) if length > 0 && !buffer.is_null() => fs::read_link(text, buffer, length),
            Some(_) => -22,
            None => -2,
        };
    }
    if length == 0 {
        return -22;
    }
    if buffer.is_null() {
        return -14;
    }
    let target = fs::TTY_PATH.as_bytes();
    let count = length.min(target.len());
    core::ptr::copy_nonoverlapping(target.as_ptr(), buffer, count);
    count as i64
}

unsafe fn fill_stat(buffer: *mut u8, mode: u32, size: u64, ino: u64) {
    core::ptr::write_bytes(buffer, 0, 144);
    core::ptr::write_unaligned(buffer.add(8) as *mut u64, ino);
    core::ptr::write_unaligned(buffer.add(16) as *mut u64, 1);
    core::ptr::write_unaligned(buffer.add(24) as *mut u32, mode);
    core::ptr::write_unaligned(buffer.add(48) as *mut u64, size);
    core::ptr::write_unaligned(buffer.add(56) as *mut u64, 4096);
    core::ptr::write_unaligned(buffer.add(64) as *mut u64, size.div_ceil(512));
}

static mut WALL_BASE: u64 = 0;

/// Unix seconds at boot: the host clock (through the paravirtual interface) minus uptime.
/// Without a host clock the guest reports a fixed recent date rather than 1970.
unsafe fn wall_base() -> u64 {
    if WALL_BASE == 0 {
        let host = if crate::pv::present() { crate::pv::call(crate::pv::OP_TIME, 0, 0, 0, 0) } else { 0 };
        let now = if host > 0 { Some(host as u64) } else { crate::rtc::unix_time() };
        WALL_BASE = match now {
            Some(now) => now.saturating_sub(crate::apic::ticks() / 100),
            None => 1_796_256_000,
        };
    }
    WALL_BASE
}

static mut ARGV_STORE: [[u8; 128]; 16] = [[0; 128]; 16];

unsafe fn sys_spawn(path_pointer: u64, argv_pointer: u64) -> u64 {
    let path = match read_path(path_pointer as *const u8) {
        Some(path) => path,
        None => return (-2i64) as u64,
    };
    let image = match fs::file_data(path) {
        Some(image) => image,
        None => return (-2i64) as u64,
    };
    let mut lengths = [0usize; 16];
    let mut count = 0usize;
    if argv_pointer != 0 {
        while count < 16 {
            let item = core::ptr::read_unaligned((argv_pointer as *const u64).add(count));
            if item == 0 {
                break;
            }
            let mut length = 0usize;
            while length < 127 {
                let byte = core::ptr::read_volatile((item as *const u8).add(length));
                if byte == 0 {
                    break;
                }
                ARGV_STORE[count][length] = byte;
                length += 1;
            }
            lengths[count] = length;
            count += 1;
        }
    }
    let mut args: [&[u8]; 16] = [&[]; 16];
    if count == 0 {
        args[0] = path.as_bytes();
        count = 1;
    } else {
        for i in 0..count {
            args[i] = &ARGV_STORE[i][..lengths[i]];
        }
    }
    crate::exec::run(image, &args[..count]) as u64
}

#[no_mangle]
pub extern "sysv64" fn syscall_dispatch(number: u64, arg1: u64, arg2: u64, arg3: u64, arg4: u64, arg5: u64) -> u64 {
    unsafe { dispatch(number, arg1, arg2, arg3, arg4, arg5) }
}

/// The next input byte from pasted text, the keyboard or the serial line.
unsafe fn next_input() -> Option<u8> {
    if let Some(byte) = crate::desktop::paste_next() {
        return Some(byte);
    }
    match crate::keyboard::read_byte() {
        Some(byte) => Some(byte),
        None => serial::read_byte(),
    }
}

unsafe fn echo_out(bytes: &[u8]) {
    if crate::tty::echo() {
        for &b in bytes {
            serial::write_byte(b);
        }
        crate::desktop::term_write(bytes);
    }
}

/// read(0) when a program turned off line mode (ncurses, editors, pagers): bytes are delivered
/// as soon as they arrive, arrow keys become escape sequences and nothing is echoed unless asked.
unsafe fn raw_read(buffer: *mut u8, length: usize) -> u64 {
    let vmin = crate::tty::vmin().min(length);
    let vtime = crate::tty::vtime();
    let mut started = crate::apic::ticks();
    let mut count = 0usize;
    while count < length {
        match crate::tty::next_pending() {
            Some(byte) => {
                core::ptr::write_volatile(buffer.add(count), byte);
                count += 1;
            }
            None => break,
        }
    }
    loop {
        if count >= length {
            return count as u64;
        }
        crate::virtio_input::poll();
        crate::keyboard::poll_ps2();
        match next_input() {
            Some(byte) if crate::desktop::key(byte) => {}
            Some(3) if crate::tty::isig() => {
                if crate::exec::active() {
                    crate::exec::kill(-130);
                }
            }
            Some(key) => {
                if vmin != 0 && vtime != 0 {
                    started = crate::apic::ticks();
                }
                let mut sequence = [0u8; 4];
                let n = crate::tty::translate(key, &mut sequence);
                for (i, &byte) in sequence[..n].iter().enumerate() {
                    if count < length {
                        core::ptr::write_volatile(buffer.add(count), byte);
                        count += 1;
                    } else {
                        crate::tty::stash(&sequence[i..n]);
                        break;
                    }
                }
                if crate::tty::echo() && (32..127).contains(&key) {
                    echo_out(&[key]);
                }
            }
            None => {
                if count > 0 && count >= vmin {
                    return count as u64;
                }
                if (vmin == 0 || (count > 0 && vtime != 0))
                    && crate::apic::ticks().wrapping_sub(started) >= vtime * 10
                {
                    return count as u64;
                }
                crate::tty::idle();
                crate::desktop::tick(false);
            }
        }
    }
}

/// Waits up to `timeout_ms` (forever when negative) for the next keyboard or pointer event over
/// the program's window and writes it to `buffer` as four u32 words. Returns 1, or 0 on timeout.
unsafe fn gfx_wait(buffer: *mut u8, timeout_ms: i64) -> i64 {
    let start = crate::apic::ticks();
    loop {
        crate::virtio_input::poll();
        crate::desktop::tick(false);
        while let Some(byte) = next_input() {
            if !crate::desktop::key(byte) && crate::desktop::gfx_focused() {
                crate::gfx::push(crate::gfx::Event { kind: crate::gfx::KEY, x: byte as i32, y: 0, value: 1 });
            }
        }
        if let Some(event) = crate::gfx::pop() {
            let words = buffer as *mut u32;
            core::ptr::write_unaligned(words, event.kind);
            core::ptr::write_unaligned(words.add(1), event.x as u32);
            core::ptr::write_unaligned(words.add(2), event.y as u32);
            core::ptr::write_unaligned(words.add(3), event.value);
            return 1;
        }
        if timeout_ms == 0 || (timeout_ms > 0 && crate::apic::ticks().wrapping_sub(start) * 10 >= timeout_ms as u64) {
            return 0;
        }
        crate::tty::idle();
    }
}

unsafe fn dispatch(number: u64, arg1: u64, arg2: u64, arg3: u64, arg4: u64, arg5: u64) -> u64 {
    crate::desktop::SYSCALLS += 1;
    crate::desktop::tick(false);
    let child = crate::exec::active();
    match number {
        0 => {
            if crate::sock::is_sock(arg1) {
                return crate::sock::recvfrom(arg1, arg2 as *mut u8, arg3 as usize, core::ptr::null_mut(), core::ptr::null_mut()) as u64;
            }
            let buffer = arg2 as *mut u8;
            let length = arg3 as usize;
            if length == 0 {
                return 0;
            }
            if arg1 == 0 && crate::pipe::stdin_is_pipe() {
                return crate::pipe::read(core::slice::from_raw_parts_mut(buffer, length)) as u64;
            }
            if tty::is_terminal(arg1) {
                crate::desktop::tick(true);
                if !crate::tty::canonical() {
                    return raw_read(buffer, length);
                }
                let mut count = 0usize;
                crate::tty::history_rewind();
                while count < length {
                    crate::virtio_input::poll();
                    crate::keyboard::poll_ps2();
                    match next_input() {
                        Some(byte) if crate::desktop::key(byte) => {}
                        Some(3) if crate::tty::isig() => {
                            echo_out(b"^C\n");
                            if crate::exec::active() {
                                crate::exec::kill(-130);
                            }
                            core::ptr::write_volatile(buffer, b'\n');
                            return 1;
                        }
                        Some(4) if crate::exec::active() && count == 0 => return 0,
                        Some(0x15) => {
                            while count > 0 {
                                count -= 1;
                                echo_out(&[8, b' ', 8]);
                            }
                        }
                        Some(key @ (0x81 | 0x82)) if !crate::exec::active() => {
                            let recalled = if key == 0x81 { crate::tty::history_up() } else { crate::tty::history_down() };
                            if let Some(line) = recalled {
                                while count > 0 {
                                    count -= 1;
                                    echo_out(&[8, b' ', 8]);
                                }
                                for &b in line.iter().take(length.saturating_sub(1)) {
                                    core::ptr::write_volatile(buffer.add(count), b);
                                    echo_out(&[b]);
                                    count += 1;
                                }
                            }
                        }
                        Some(byte) if byte == 8 || byte == 0x7F => {
                            if count > 0 {
                                count -= 1;
                                echo_out(&[8, b' ', 8]);
                            }
                        }
                        Some(byte) => {
                            // Control bytes (Ctrl+letter shortcuts, arrows at 0x81+) are for
                            // GUI apps; the line editor only takes printable text.
                            if (32..127).contains(&byte) || byte == b'\n' {
                                core::ptr::write_volatile(buffer.add(count), byte);
                                echo_out(&[byte]);
                                count += 1;
                                if byte == b'\n' {
                                    break;
                                }
                            }
                        }
                        None => {
                            // Sleep until the next interrupt (timer at 100 Hz, keyboard) instead of
                            // spinning, so an idle desktop does not burn a whole CPU core.
                            crate::tty::idle();
                            crate::desktop::tick(false);
                        }
                    }
                }
                if !crate::exec::active() {
                    crate::tty::history_add(core::slice::from_raw_parts(buffer, count));
                }
                count as u64
            } else {
                fs::read(arg1 as usize, arg2 as *mut u8, arg3 as usize) as u64
            }
        }
        1 => write_fd(arg1, arg2 as *const u8, arg3 as usize) as u64,
        20 => {
            // writev(fd, iov, count)
            let mut total = 0u64;
            for i in 0..arg3 as usize {
                let vector = (arg2 as *const u64).add(i * 2);
                let length = core::ptr::read_unaligned(vector.add(1)) as usize;
                let written = write_fd(arg1, core::ptr::read_unaligned(vector) as *const u8, length);
                if written < 0 {
                    return if total > 0 { total } else { written as u64 };
                }
                total += written as u64;
                if (written as usize) < length {
                    break;
                }
            }
            total
        }
        25 => crate::exec::sys_mremap(arg1, arg2, arg3, arg4) as u64,
        46 => crate::sock::sendmsg(arg1, arg2 as *const u8) as u64,
        47 => crate::sock::recvmsg(arg1, arg2 as *mut u8) as u64,
        19 => {
            // readv(fd, iov, count): musl's stdio reads files through this.
            let mut total = 0u64;
            for i in 0..arg3 as usize {
                let base = core::ptr::read_unaligned((arg2 as *const u64).add(i * 2));
                let len = core::ptr::read_unaligned((arg2 as *const u64).add(i * 2 + 1));
                if len == 0 {
                    continue;
                }
                let got = dispatch(0, arg1, base, len, 0, 0) as i64;
                if got < 0 {
                    return if total > 0 { total } else { got as u64 };
                }
                total += got as u64;
                if (got as u64) < len {
                    break;
                }
            }
            total
        }
        122 | 123 => 0,
        41 => crate::sock::socket(arg1, arg2) as u64,
        42 => crate::sock::connect(arg1, arg2 as *const u8, arg3) as u64,
        44 => crate::sock::sendto(arg1, arg2 as *const u8, arg3 as usize, arg5 as *const u8, crate::syscall::syscall_arg6) as u64,
        45 => crate::sock::recvfrom(arg1, arg2 as *mut u8, arg3 as usize, arg5 as *mut u8, crate::syscall::syscall_arg6 as *mut u32) as u64,
        48 | 49 | 54 => 0,
        51 | 52 => {
            core::ptr::write_bytes(arg2 as *mut u8, 0, 16);
            *(arg2 as *mut u16) = 2;
            if arg3 != 0 {
                *(arg3 as *mut u32) = 16;
            }
            0
        }
        55 => {
            if arg4 != 0 {
                *(arg4 as *mut u32) = 0;
            }
            if arg5 != 0 {
                *(arg5 as *mut u32) = 4;
            }
            0
        }
        7 => crate::sock::poll(arg1 as *mut u8, arg2 as usize, arg3 as i32 as i64) as u64,
        271 => {
            let timeout = if arg3 == 0 { -1 } else { core::ptr::read_unaligned(arg3 as *const i64) * 1000 + core::ptr::read_unaligned((arg3 as *const i64).add(1)) / 1_000_000 };
            crate::sock::poll(arg1 as *mut u8, arg2 as usize, timeout) as u64
        }
        23 | 270 => {
            let timeout = if arg5 == 0 {
                -1
            } else if number == 23 {
                core::ptr::read_unaligned(arg5 as *const i64) * 1000 + core::ptr::read_unaligned((arg5 as *const i64).add(1)) / 1000
            } else {
                core::ptr::read_unaligned(arg5 as *const i64) * 1000 + core::ptr::read_unaligned((arg5 as *const i64).add(1)) / 1_000_000
            };
            crate::sock::select(arg1 as usize, arg2 as *mut u64, arg3 as *mut u64, timeout) as u64
        }
        83 => match read_path(arg1 as *const u8) {
            Some(path) => fs::make_dir(path) as u64,
            None => (-2i64) as u64,
        },
        84 | 87 => match read_path(arg1 as *const u8) {
            Some(path) => fs::remove_path(path) as u64,
            None => (-2i64) as u64,
        },
        2 | 257 => {
            let pointer = if number == 2 { arg1 } else { arg2 };
            match read_path(pointer as *const u8) {
                Some(path) => fs::open(path) as u64,
                None => (-2i64) as u64,
            }
        }
        3 => if crate::sock::is_sock(arg1) { crate::sock::close(arg1) as u64 } else { fs::close(arg1 as usize) as u64 },
        4 | 6 | 262 => {
            let (pointer, buffer) = if number == 262 { (arg2, arg3) } else { (arg1, arg2) };
            if number == 262 && core::ptr::read_volatile(pointer as *const u8) == 0 {
                return match fs::stat_fd(arg1 as usize) {
                    Some((mode, size)) => {
                        fill_stat(buffer as *mut u8, mode, size, fs::ino_of_fd(arg1 as usize));
                        0
                    }
                    None => (-9i64) as u64,
                };
            }
            match read_path(pointer as *const u8).and_then(|path| fs::stat_path(path).map(|stat| (stat, fs::ino_of_path(path)))) {
                Some(((mode, size), ino)) => {
                    fill_stat(buffer as *mut u8, mode, size, ino);
                    0
                }
                None => (-2i64) as u64,
            }
        }
        5 => {
            match fs::stat_fd(arg1 as usize) {
                Some((mode, size)) => {
                    fill_stat(arg2 as *mut u8, mode, size, fs::ino_of_fd(arg1 as usize));
                    0
                }
                None => (-9i64) as u64,
            }
        }
        8 => fs::lseek(arg1 as usize, arg2 as i64, arg3) as u64,
        9 => crate::exec::sys_mmap(arg1, arg2, arg3, arg4, arg5, crate::syscall::syscall_arg6) as u64,
        10 | 13 | 14 | 131 | 273 | 24 => 0,
        11 => crate::exec::sys_munmap(arg1, arg2) as u64,
        12 => crate::exec::sys_brk(arg1),
        16 => {
            // ioctl: enough of a terminal for ncurses (termios + window size).
            if crate::sock::is_sock(arg1) {
                return crate::sock::ioctl(arg1, arg2, arg3) as u64;
            }
            if !tty::is_terminal(arg1) {
                return (-25i64) as u64;
            }
            match arg2 {
                0x5401 => {
                    crate::tty::get(arg3 as *mut u8);
                    0
                }
                0x5402 | 0x5403 | 0x5404 => {
                    crate::tty::set(arg3 as *const u8);
                    0
                }
                0x5405 | 0x540B | 0x5410 | 0x5414 => 0,
                0x5413 => {
                    let (rows, cols) = crate::desktop::size();
                    core::ptr::write_unaligned(arg3 as *mut u16, rows);
                    core::ptr::write_unaligned((arg3 as *mut u16).add(1), cols);
                    core::ptr::write_unaligned((arg3 as *mut u16).add(2), 0);
                    core::ptr::write_unaligned((arg3 as *mut u16).add(3), 0);
                    0
                }
                _ => (-25i64) as u64,
            }
        }
        21 | 269 | 439 => {
            let pointer = if number == 21 { arg1 } else { arg2 };
            match read_path(pointer as *const u8).and_then(|path| fs::stat_path(path)) {
                Some(_) => 0,
                None => (-2i64) as u64,
            }
        }
        40 => {
            // sendfile(out_fd, in_fd, offset, count)
            let count = arg4 as usize;
            let mut buffer = [0u8; 4096];
            let mut total = 0usize;
            while total < count {
                let want = (count - total).min(buffer.len());
                let read = fs::read(arg2 as usize, buffer.as_mut_ptr(), want);
                if read <= 0 {
                    break;
                }
                let bytes = &buffer[..read as usize];
                if crate::pipe::capturing() {
                    crate::pipe::write(bytes);
                } else {
                    do_write(bytes.as_ptr(), bytes.len());
                }
                total += read as usize;
            }
            total as u64
        }
        39 | 186 | 218 => if child { 2 } else { 1 },
        59 => sys_spawn(arg1, arg2),
        63 => crate::exec::sys_uname(arg1 as *mut u8) as u64,
        79 => {
            core::ptr::copy_nonoverlapping(b"/\0".as_ptr(), arg1 as *mut u8, 2);
            2
        }
        89 => readlink(arg1 as *const u8, arg2 as *mut u8, arg3 as usize) as u64,
        267 => readlink(arg2 as *const u8, arg3 as *mut u8, arg4 as usize) as u64,
        72 => if crate::sock::is_sock(arg1) { crate::sock::fcntl(arg1, arg2, arg3) as u64 } else { 0 },
        102 | 104 | 107 | 108 => 0,
        137 => {
            let base = arg2 as *mut u8;
            core::ptr::write_bytes(base, 0, 88);
            let free = (crate::fs::arena_free() / 4096) as u64;
            let total = (16 * 1024 * 1024 / 4096) as u64;
            core::ptr::write_unaligned(base as *mut u64, 4096);
            core::ptr::write_unaligned(base.add(8) as *mut u64, 4096);
            core::ptr::write_unaligned(base.add(16) as *mut u64, total);
            core::ptr::write_unaligned(base.add(24) as *mut u64, free);
            core::ptr::write_unaligned(base.add(32) as *mut u64, free);
            core::ptr::write_unaligned(base.add(40) as *mut u64, 512);
            core::ptr::write_unaligned(base.add(48) as *mut u64, 256);
            core::ptr::write_unaligned(base.add(56) as *mut u64, 256);
            core::ptr::write_unaligned(base.add(80) as *mut u64, 255);
            0
        }
        99 => {
            let base = arg1 as *mut u8;
            core::ptr::write_bytes(base, 0, 112);
            let free = crate::memory::free_frames() * 4;
            let total = free + crate::memory::image_bytes() / 1024;
            core::ptr::write_unaligned(base as *mut u64, crate::apic::ticks() / 100);
            core::ptr::write_unaligned(base.add(32) as *mut u64, total);
            core::ptr::write_unaligned(base.add(40) as *mut u64, free);
            core::ptr::write_unaligned(base.add(80) as *mut u16, 1);
            core::ptr::write_unaligned(base.add(104) as *mut u32, 1024);
            0
        }
        110 => 1,
        158 => crate::exec::sys_arch_prctl(arg1, arg2) as u64,
        201 => crate::apic::ticks() / 100 + wall_base(),
        228 => {
            let ticks = crate::apic::ticks();
            let offset = if arg1 == 0 || arg1 == 5 { wall_base() } else { 0 };
            core::ptr::write_unaligned(arg2 as *mut u64, ticks / 100 + offset);
            core::ptr::write_unaligned((arg2 as *mut u64).add(1), (ticks % 100) * 10_000_000);
            0
        }
        318 => crate::exec::sys_random(arg1 as *mut u8, arg2 as usize) as u64,
        217 => fs::getdents(arg1 as usize, arg2 as *mut u8, arg3 as usize) as u64,
        60 | 231 => {
            if child {
                crate::exec::kill(arg1 as i64 & 0xFF);
            }
            serial::write_str("ring3: exit syscall\n");
            loop {
                asm!("hlt", options(nomem, nostack, preserves_flags))
            }
        }
        500 => fs::processes(arg1 as *mut u8, arg2 as usize) as u64,
        501 => fs::package_list(arg1 as *mut u8, arg2 as usize) as u64,
        502 => match read_path(arg1 as *const u8) {
            Some(name) => fs::package_install(name) as u64,
            None => (-2i64) as u64,
        },
        503 => match read_path(arg1 as *const u8) {
            Some(name) => fs::package_remove(name) as u64,
            None => (-2i64) as u64,
        },
        504 => match read_path(arg1 as *const u8) {
            Some(url) => {
                let secure = url.starts_with("https://");
                let url = if secure { &url[8..] } else { url.strip_prefix("http://").unwrap_or(url) };
                let (host, path) = match url.find('/') {
                    Some(i) => (&url[..i], &url[i..]),
                    None => (url, "/"),
                };
                let blob = blob();
                let fetched = if secure { crate::net::get_https(host, path, blob) } else { crate::net::get(host, path, blob) };
                match fetched {
                    Ok((status, length)) => {
                        BLOB_LEN = length;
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
        505 => {
            let offset = arg1 as usize;
            if offset >= BLOB_LEN {
                0
            } else {
                let count = (arg3 as usize).min(BLOB_LEN - offset);
                core::ptr::copy_nonoverlapping(blob().as_ptr().add(offset), arg2 as *mut u8, count);
                count as u64
            }
        }
        284 => crate::sock::eventfd(arg1, 0) as u64,
        324 => 0, // membarrier: nothing to flush on one core
        290 => crate::sock::eventfd(arg1, arg2) as u64,
        530 => crate::net::fetch_start(arg1 as *const u8, arg2 as usize) as u64,
        531 => crate::net::fetch_poll(arg1) as u64,
        532 => crate::net::fetch_read(arg1, arg2 as *mut u8, arg3 as usize) as u64,
        533 => crate::net::fetch_close(arg1) as u64,
        534 => crate::net::fetch_info(arg1, arg2) as u64,
        555 => crate::net::ws_open(arg1 as *const u8, arg2 as usize) as u64,
        556 => crate::net::ws_send(arg1, arg2 as *const u8, arg3 as usize) as u64,
        557 => crate::net::ws_recv(arg1, arg2 as *mut u8, arg3 as usize) as u64,
        558 => crate::net::ws_close(arg1) as u64,
        520 => crate::gfx::open(arg1, arg2) as u64,
        521 => {
            crate::desktop::gfx_update();
            0
        }
        522 => gfx_wait(arg1 as *mut u8, arg2 as i64) as u64,
        523 => {
            crate::gfx::close();
            0
        }
        517 => match read_path(arg1 as *const u8) {
            Some(path) => fs::write_file(path, &blob()[..BLOB_LEN]) as u64,
            None => (-2i64) as u64,
        },
        514 => {
            crate::pipe::capture(arg1 != 0);
            0
        }
        516 => {
            crate::pipe::stdin_mode(arg1 != 0);
            0
        }
        515 => {
            crate::pipe::reset();
            0
        }
        509 => match read_path(arg1 as *const u8) {
            Some(path) => fs::remove_path(path) as u64,
            None => (-2i64) as u64,
        },
        510 => match read_path(arg1 as *const u8) {
            Some(path) => fs::make_dir(path) as u64,
            None => (-2i64) as u64,
        },
        508 => match read_path(arg1 as *const u8) {
            Some(path) => {
                let data = core::slice::from_raw_parts(arg2 as *const u8, arg3 as usize);
                fs::write_file(path, data) as u64
            }
            None => (-2i64) as u64,
        },
        506 => match crate::apk::update("dl-cdn.alpinelinux.org", "/alpine/latest-stable/main/x86_64/APKINDEX.tar.gz") {
            Ok(count) => count as u64,
            Err(reason) => {
                serial::write_str("apk: ");
                serial::write_str(reason);
                serial::write_str("\n");
                (-5i64) as u64
            }
        },
        507 => match read_path(arg1 as *const u8) {
            Some(term) => {
                let out = core::slice::from_raw_parts_mut(arg2 as *mut u8, arg3 as usize);
                crate::apk::search(term.as_bytes(), out) as u64
            }
            None => (-2i64) as u64,
        },
        _ => {
            if child {
                serial::write_str("syscall: unimplemented ");
                serial::write_dec(number);
                serial::write_str("\n");
            }
            (-38i64) as u64
        }
    }
}
