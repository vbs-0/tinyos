#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;

const AT_FDCWD: u64 = (-100i64) as u64;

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

fn open(path: &[u8]) -> i64 {
    let mut resolved = [0u8; 128];
    let path = resolve_path(path, &mut resolved);
    let mut buffer = [0u8; 128];
    let length = path.len().min(127);
    buffer[..length].copy_from_slice(&path[..length]);
    syscall3(257, AT_FDCWD, buffer.as_ptr() as u64, 0) as i64
}

fn close(fd: u64) {
    syscall3(3, fd, 0, 0);
}

fn print_mode(mode: u32, is_dir: bool) {
    write(if is_dir { b"d" } else { b"-" });
    for shift in [6u32, 3, 0] {
        let bits = (mode >> shift) & 7;
        write(if bits & 4 != 0 { b"r" } else { b"-" });
        write(if bits & 2 != 0 { b"w" } else { b"-" });
        write(if bits & 1 != 0 { b"x" } else { b"-" });
    }
}

fn list_dir_long(path: &[u8]) {
    // A plain file: print one line instead of listing a directory.
    let mut single = [0u8; 144];
    if syscall3(4, path.as_ptr() as u64, single.as_mut_ptr() as u64, 0) as i64 >= 0 {
        let mode = u32::from_le_bytes(single[24..28].try_into().unwrap());
        if mode & 0o040000 == 0 {
            let size = u64::from_le_bytes(single[48..56].try_into().unwrap());
            print_mode(mode, false);
            write(b" ");
            write_dec(size);
            write(b" ");
            write(path);
            write(b"\n");
            return;
        }
    }
    let fd = open(path);
    if fd < 0 {
        write(b"ls: no such directory\n");
        return;
    }
    let mut buffer = [0u8; 512];
    loop {
        let count = syscall3(217, fd as u64, buffer.as_mut_ptr() as u64, buffer.len() as u64) as i64;
        if count <= 0 {
            break;
        }
        let mut at = 0usize;
        while at + 19 <= count as usize {
            let record = &buffer[at..count as usize];
            let name_len = u16::from_le_bytes([record[16], record[17]]) as usize;
            let kind = record[18];
            let name_at = 19;
            let mut end = name_at;
            while end < record.len() && record[end] != 0 {
                end += 1;
            }
            let name = &record[name_at..end];
            let is_dir = kind == 4;
            let mut full = [0u8; 128];
            let base = if path == b"/" { 0 } else { path.len() };
            if base == 0 {
                full[0] = b'/';
            } else {
                full[..base].copy_from_slice(&path[..base]);
                full[base] = b'/';
            }
            let start = if base > 0 { base + 1 } else { 1 };
            let n = name.len().min(128 - start);
            full[start..start + n].copy_from_slice(&name[..n]);
            let mut info = [0u8; 144];
            let stat_result = syscall3(4, full.as_ptr() as u64, info.as_mut_ptr() as u64, 0) as i64;
            let mode = if stat_result >= 0 { u32::from_le_bytes(info[24..28].try_into().unwrap()) } else { 0 };
            let size = if stat_result >= 0 { u64::from_le_bytes(info[48..56].try_into().unwrap()) } else { 0 };
            print_mode(mode, is_dir);
            write(b" ");
            let mut digits = [b' '; 10];
            let mut value = size;
            let mut index = digits.len();
            loop {
                index -= 1;
                digits[index] = b'0' + (value % 10) as u8;
                value /= 10;
                if value == 0 || index == 0 {
                    break;
                }
            }
            write(&digits[index..]);
            write(b" ");
            write(name);
            write(b"\n");
            at += name_len.max(1);
        }
    }
    close(fd as u64);
}

fn list_dir(path: &[u8]) {
    let fd = open(path);
    if fd < 0 {
        write(b"ls: no such directory\n");
        return;
    }
    let mut buffer = [0u8; 512];
    loop {
        let count = syscall3(217, fd as u64, buffer.as_mut_ptr() as u64, buffer.len() as u64) as i64;
        if count <= 0 {
            break;
        }
        let mut offset = 0usize;
        while offset < count as usize {
            let record_length =
                u16::from_le_bytes([buffer[offset + 16], buffer[offset + 17]]) as usize;
            let name_start = offset + 19;
            let mut name_end = name_start;
            while buffer[name_end] != 0 {
                name_end += 1;
            }
            write(&buffer[name_start..name_end]);
            write(b"\n");
            offset += record_length;
        }
    }
    close(fd as u64);
}

fn cat(path: &[u8]) {
    if path.is_empty() {
        write(b"cat: usage: cat <file>\n");
        return;
    }
    let mut info = [0u8; 144];
    let mut resolved = [0u8; 128];
    let target = resolve_path(path, &mut resolved);
    if syscall3(4, target.as_ptr() as u64, info.as_mut_ptr() as u64, 0) as i64 >= 0 {
        let mode = u32::from_le_bytes(info[24..28].try_into().unwrap());
        if mode & 0o040000 != 0 {
            write(b"cat: is a directory\n");
            return;
        }
    }
    let fd = open(path);
    if fd < 0 {
        write(b"cat: no such file\n");
        return;
    }
    let mut buffer = [0u8; 256];
    loop {
        let count = syscall3(0, fd as u64, buffer.as_mut_ptr() as u64, buffer.len() as u64) as i64;
        if count <= 0 {
            break;
        }
        write(&buffer[..count as usize]);
    }
    close(fd as u64);
}

fn ps() {
    let mut buffer = [0u8; 256];
    let count = syscall3(500, buffer.as_mut_ptr() as u64, buffer.len() as u64, 0) as i64;
    if count > 0 {
        write(&buffer[..count as usize]);
    }
}

fn pkg(argument: &[u8]) {
    if argument == b"list" || argument.is_empty() {
        let mut buffer = [0u8; 256];
        let count = syscall3(501, buffer.as_mut_ptr() as u64, buffer.len() as u64, 0) as i64;
        if count > 0 {
            write(&buffer[..count as usize]);
        }
        return;
    }
    if argument == b"update" {
        write(b"[pkg] updating from dl-cdn.alpinelinux.org (main)...\n");
        let count = syscall3(506, 0, 0, 0) as i64;
        if count < 0 {
            write(b"[pkg] update failed (is the network up?)\n");
        } else {
            write(b"[pkg] index loaded: ");
            write_dec(count as u64);
            write(b" packages\n");
        }
        return;
    }
    if let Some(term) = argument.strip_prefix(b"search ") {
        if term.is_empty() {
            write(b"pkg: usage: pkg search <term>\n");
            return;
        }
        let mut name = [0u8; 64];
        let length = term.len().min(63);
        name[..length].copy_from_slice(&term[..length]);
        let mut results = [0u8; 1024];
        let count = syscall3(507, name.as_ptr() as u64, results.as_mut_ptr() as u64, results.len() as u64) as i64;
        if count <= 0 {
            write(b"[pkg] no matches (run pkg update first)\n");
        } else {
            write(&results[..count as usize]);
        }
        return;
    }
    if let Some(name) = argument.strip_prefix(b"install ") {
        if name.is_empty() {
            write(b"pkg: usage: pkg install <name>\n");
            return;
        }
        let result = pkg_call(502, name);
        if result == 0 {
            write(b"[pkg] installed\n");
        } else {
            write(match result {
                -2 => &b"[pkg] no such package (try: pkg update, pkg search <term>)\n"[..],
                -5 => &b"[pkg] download failed\n"[..],
                -27 => &b"[pkg] package is too large for the 64 MB download buffer\n"[..],
                -28 => &b"[pkg] no space left in the package store\n"[..],
                -74 => &b"[pkg] checksum mismatch, nothing installed\n"[..],
                _ => &b"[pkg] install failed\n"[..],
            });
        }
        return;
    }
    if let Some(name) = argument.strip_prefix(b"remove ") {
        if name.is_empty() {
            write(b"pkg: usage: pkg remove <name>\n");
            return;
        }
        let result = pkg_call(503, name);
        if result == 0 {
            write(b"[pkg] removed\n");
        } else {
            write(b"[pkg] remove failed\n");
        }
        return;
    }
    write(b"pkg: list | update | search <term> | install <name> | remove <name>\n");
}

fn write_dec(mut value: u64) {
    let mut digits = [0u8; 20];
    let mut index = digits.len();
    loop {
        index -= 1;
        digits[index] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    write(&digits[index..]);
}

fn fetch(argument: &[u8]) {
    let (url, target) = split_words(argument);
    if url.is_empty() {
        write(b"fetch: usage: fetch <host>/<path> [file]\n");
        return;
    }
    let mut buffer = [0u8; 128];
    let length = url.len().min(127);
    buffer[..length].copy_from_slice(&url[..length]);
    let result = syscall3(504, buffer.as_ptr() as u64, 0, 0) as i64;
    if result < 0 {
        write(b"fetch: failed (is the network up?)\n");
        return;
    }
    write(b"HTTP ");
    write_dec((result as u64) >> 32);
    write(b", ");
    write_dec((result as u64) & 0xFFFF_FFFF);
    write(b" bytes\n");
    if !target.is_empty() {
        let mut resolved = [0u8; 128];
        let path = resolve_path(target, &mut resolved);
        let mut buffer = [0u8; 128];
        let length = path.len().min(127);
        buffer[..length].copy_from_slice(&path[..length]);
        if (syscall3(517, buffer.as_ptr() as u64, 0, 0) as i64) < 0 {
            write(b"fetch: could not save the file\n");
        } else {
            write(b"saved to ");
            write(path);
            write(b"\n");
        }
        return;
    }
    let mut preview = [0u8; 200];
    let count = syscall3(505, 0, preview.as_mut_ptr() as u64, preview.len() as u64) as usize;
    let mut printable = 0;
    while printable < count && (preview[printable] == b'\n' || (preview[printable] >= 0x20 && preview[printable] < 0x7F)) {
        printable += 1;
    }
    write(&preview[..printable]);
    write(b"\n");
}

fn exists(path: &[u8]) -> bool {
    let fd = open(path);
    if fd >= 0 {
        close(fd as u64);
        true
    } else {
        false
    }
}

fn run_program(path: &[u8], words: &[&[u8]]) {
    let mut path_buffer = [0u8; 64];
    let path_length = path.len().min(63);
    path_buffer[..path_length].copy_from_slice(&path[..path_length]);
    let mut storage = [[0u8; 64]; 16];
    let mut pointers = [0u64; 17];
    let mut count = 0usize;
    for word in words.iter().take(16) {
        let length = word.len().min(63);
        storage[count][..length].copy_from_slice(&word[..length]);
        pointers[count] = storage[count].as_ptr() as u64;
        count += 1;
    }
    let status = syscall3(59, path_buffer.as_ptr() as u64, pointers.as_ptr() as u64, 0) as i64;
    if status < 0 {
        write(match status {
            -8 => &b"exec: not a supported executable (static-PIE x86_64 only)\n"[..],
            -12 => &b"exec: out of memory\n"[..],
            -11 => &b"exec: program crashed\n"[..],
            _ => &b"exec: failed\n"[..],
        });
    } else if status != 0 {
        write(b"[exit ");
        write_dec(status as u64);
        write(b"]\n");
    }
}

fn external(command: &[u8], argument: &[u8]) -> bool {
    let mut path = [0u8; 64];
    let mut found: Option<usize> = None;
    if command.first() == Some(&b'/') && command.len() < 64 && exists(command) {
        path[..command.len()].copy_from_slice(command);
        found = Some(command.len());
    }
    for prefix in [&b"/bin/"[..], b"/usr/bin/"] {
        if found.is_some() || command.len() + prefix.len() >= 64 {
            continue;
        }
        path[..prefix.len()].copy_from_slice(prefix);
        path[prefix.len()..prefix.len() + command.len()].copy_from_slice(command);
        if exists(&path[..prefix.len() + command.len()]) {
            found = Some(prefix.len() + command.len());
            break;
        }
    }
    let path = &path[..found.unwrap_or(0)];

    let mut words: [&[u8]; 16] = [&[]; 16];
    let mut count = 0usize;
    let direct = found.is_some();
    let busybox = b"/bin/busybox.static";
    if !direct && !exists(busybox) {
        return false;
    }
    if direct {
        words[0] = command;
        count = 1;
    } else {
        words[0] = b"busybox.static";
        words[1] = command;
        count = 2;
    }
    let (tokens, token_count) = tokenize(argument);
    for word in tokens.iter().take(token_count) {
        if !word.is_empty() && count < 16 {
            words[count] = word;
            count += 1;
        }
    }
    run_program(if direct { path } else { busybox }, &words[..count]);
    true
}

static mut CWD: [u8; 96] = [0; 96];
static mut CWD_LEN: usize = 1;

fn cwd() -> &'static [u8] {
    unsafe { core::slice::from_raw_parts((&raw const CWD) as *const u8, CWD_LEN) }
}

/// Resolves `path` against the current directory unless it is absolute.
fn resolve_path<'a>(path: &'a [u8], buffer: &'a mut [u8; 128]) -> &'a [u8] {
    if path.is_empty() {
        return cwd();
    }
    if path[0] == b'/' {
        let length = path.len().min(127);
        buffer[..length].copy_from_slice(&path[..length]);
        return &buffer[..length];
    }
    let base = cwd();
    let length = base.len().min(127);
    buffer[..length].copy_from_slice(&base[..length]);
    let mut used = length;
    if used > 1 {
        buffer[used] = b'/';
        used += 1;
    }
    let tail = path.len().min(128 - used);
    buffer[used..used + tail].copy_from_slice(&path[..tail]);
    used += tail;
    &buffer[..used]
}

fn change_dir(path: &[u8]) {
    if path.is_empty() {
        unsafe {
            (&raw mut CWD as *mut u8).write(b'/');
            CWD_LEN = 1;
        }
        return;
    }
    let mut buffer = [0u8; 128];
    let resolved = resolve_path(path, &mut buffer);
    // Normalize "." and ".." segments.
    let mut out = [0u8; 96];
    let mut used = 0usize;
    for part in resolved.split(|byte| *byte == b'/') {
        if part.is_empty() || part == b"." {
            continue;
        }
        if part == b".." {
            while used > 0 && out[used - 1] != b'/' {
                used -= 1;
            }
            if used > 0 {
                used -= 1;
            }
            continue;
        }
        if used > 0 {
            out[used] = b'/';
            used += 1;
        }
        if used + part.len() > out.len() {
            write(b"cd: path too long\n");
            return;
        }
        out[used..used + part.len()].copy_from_slice(part);
        used += part.len();
    }
    if used == 0 {
        out[0] = b'/';
        used = 1;
    }
    // Keep an absolute path so later relative resolutions start from the root.
    let mut absolute = [0u8; 96];
    absolute[0] = b'/';
    let used = if used == 1 && out[0] == b'/' {
        1
    } else {
        absolute[1..1 + used].copy_from_slice(&out[..used]);
        used + 1
    };
    let fd = open(&absolute[..used]);
    if fd < 0 {
        write(b"cd: no such directory\n");
        return;
    }
    close(fd as u64);
    unsafe {
        (&raw mut CWD as *mut u8).copy_from_nonoverlapping(absolute.as_ptr(), used);
        CWD_LEN = used;
    }
}

fn read_file(path: &[u8], out: &mut [u8]) -> usize {
    let fd = open(path);
    if fd < 0 {
        return 0;
    }
    let mut length = 0usize;
    loop {
        let count = syscall3(0, fd as u64, out[length..].as_mut_ptr() as u64, (out.len() - length) as u64) as i64;
        if count <= 0 || length >= out.len() {
            break;
        }
        length += count as usize;
    }
    close(fd as u64);
    length
}

fn number_after(text: &[u8], key: &[u8]) -> u64 {
    let mut at = 0usize;
    while at + key.len() <= text.len() {
        if &text[at..at + key.len()] == key {
            let mut value = 0u64;
            let mut i = at + key.len();
            while i < text.len() && text[i].is_ascii_digit() {
                value = value * 10 + (text[i] - b'0') as u64;
                i += 1;
            }
            return value;
        }
        at += 1;
    }
    0
}

fn free_command() {
    let mut text = [0u8; 512];
    let length = read_file(b"/proc/meminfo", &mut text);
    let total = number_after(&text[..length], b"MemTotal: ");
    let free = number_after(&text[..length], b"MemFree: ");
    let used = total.saturating_sub(free);
    write(b"              total        used        free\n");
    write(b"Mem:   ");
    write_dec(total);
    write(b" kB   ");
    write_dec(used);
    write(b" kB   ");
    write_dec(free);
    write(b" kB\n");
}

fn df_command() {
    let mut info = [0u8; 88];
    let result = syscall3(137, 0, info.as_mut_ptr() as u64, 0) as i64;
    if result < 0 {
        write(b"df: not supported\n");
        return;
    }
    let block = u64::from_le_bytes(info[0..8].try_into().unwrap());
    let blocks = u64::from_le_bytes(info[16..24].try_into().unwrap());
    let free_blocks = u64::from_le_bytes(info[24..32].try_into().unwrap());
    write(b"Filesystem     1K-blocks      Used Available Use%\n");
    write(b"ramfs         ");
    write_dec(blocks * block / 1024);
    write(b"  ");
    write_dec((blocks - free_blocks) * block / 1024);
    write(b"  ");
    write_dec(free_blocks * block / 1024);
    write(b"    ");
    write_dec(if blocks > 0 { (blocks - free_blocks) * 100 / blocks } else { 0 });
    write(b"%\n");
}

fn trim_spaces(line: &[u8]) -> &[u8] {
    let mut start = 0usize;
    let mut end = line.len();
    while start < end && line[start] == b' ' {
        start += 1;
    }
    while end > start && line[end - 1] == b' ' {
        end -= 1;
    }
    &line[start..end]
}

fn run_segment(line: &[u8]) {
    let line = trim_spaces(line);
    if line.is_empty() {
        return;
    }
    let (command, argument) = split_words(line);
    if command == b"echo" {
        if let Some(rest) = argument.strip_prefix(b"-n ") {
            write(rest);
        } else {
            write(argument);
            write(b"\n");
        }
        return;
    }
    if command == b"free" {
        free_command();
        return;
    }
    if command == b"df" {
        df_command();
        return;
    }
    if command == b"cd" {
        change_dir(argument);
        return;
    }
    if command == b"pwd" {
        write(cwd());
        write(b"\n");
        return;
    }
    if command == b"ls" {
        list_dir(if argument.is_empty() { cwd() } else { argument });
        return;
    }
    if command == b"cat" && !argument.is_empty() {
        cat(argument);
        return;
    }
    if command == b"ps" {
        ps();
        return;
    }
    if command == b"echo" {
        if let Some(rest) = argument.strip_prefix(b"-n ") {
            write(rest);
        } else {
            write(argument);
            write(b"\n");
        }
        return;
    }
    if command == b"free" {
        free_command();
        return;
    }
    if command == b"df" {
        df_command();
        return;
    }
    if command == b"mkdir" {
        make_dir(argument);
        return;
    }
    if command == b"rm" {
        remove_file(argument, false);
        return;
    }
    if command == b"cp" {
        let (source, target) = split_words(argument);
        copy_file(source, target);
        return;
    }
    if command == b"mv" {
        let (source, target) = split_words(argument);
        move_file(source, target);
        return;
    }
    if command == b"help" {
        write(b"[help] ls, cat <file>, ps, fetch <host>/<path>, mkdir, rm, cp, mv, pkg, help, exit\n");
        return;
    }
    if !external(command, argument) {
        write(command);
        write(b": command not found\n");
    }
}

fn run_script(path: &[u8]) {
    let fd = open(path);
    if fd < 0 {
        write(b"sh: no such script\n");
        return;
    }
    let mut text = [0u8; 1024];
    let mut length = 0usize;
    loop {
        let read = syscall3(0, fd as u64, text[length..].as_mut_ptr() as u64, (text.len() - length) as u64) as i64;
        if read <= 0 || length >= text.len() {
            break;
        }
        length += read as usize;
    }
    close(fd as u64);
    let mut start = 0usize;
    while start < length {
        let mut end = start;
        while end < length && text[end] != b'\n' {
            end += 1;
        }
        let line = trim_spaces(&text[start..end]);
        if !line.is_empty() && !line.starts_with(b"#") {
            if line.starts_with(b"cd ") {
                change_dir(&line[3..]);
            } else {
                run_segment(line);
            }
        }
        start = end + 1;
    }
}

fn run_pipeline(line: &[u8]) {
    let at = match line.iter().position(|byte| *byte == b'|') {
        Some(at) => at,
        None => {
            run_segment(line);
            return;
        }
    };
    let left = &line[..at];
    let right = &line[at + 1..];
    syscall3(515, 0, 0, 0);
    syscall3(514, 1, 0, 0);
    run_segment(left);
    syscall3(514, 0, 0, 0);
    syscall3(516, 1, 0, 0);
    run_segment(right);
    syscall3(516, 0, 0, 0);
    syscall3(515, 0, 0, 0);
}

static mut TOKEN_STORE: [[u8; 96]; 16] = [[0; 96]; 16];

/// Splits `argument` on spaces, honouring double quotes (which are stripped).
fn tokenize(argument: &[u8]) -> ([&'static [u8]; 16], usize) {
    let store = unsafe { &mut *(&raw mut TOKEN_STORE) };
    let mut count = 0usize;
    let mut lengths = [0usize; 16];
    let mut at = 0usize;
    while at < argument.len() && count < 16 {
        while at < argument.len() && argument[at] == b' ' {
            at += 1;
        }
        if at >= argument.len() {
            break;
        }
        let mut used = 0usize;
        if argument[at] == b'"' {
            at += 1;
            while at < argument.len() && argument[at] != b'"' {
                if used < store[count].len() {
                    store[count][used] = argument[at];
                    used += 1;
                }
                at += 1;
            }
            at += 1;
        } else {
            while at < argument.len() && argument[at] != b' ' {
                if used < store[count].len() {
                    store[count][used] = argument[at];
                    used += 1;
                }
                at += 1;
            }
        }
        lengths[count] = used;
        count += 1;
    }
    let mut words: [&'static [u8]; 16] = [&[]; 16];
    for index in 0..count {
        words[index] = unsafe { core::slice::from_raw_parts(store[index].as_ptr(), lengths[index]) };
    }
    (words, count)
}

fn split_words(argument: &[u8]) -> (&[u8], &[u8]) {
    match argument.iter().position(|byte| *byte == b' ') {
        Some(at) => (&argument[..at], &argument[at + 1..]),
        None => (argument, &[]),
    }
}

fn path_call(number: u64, path: &[u8]) -> i64 {
    let mut resolved = [0u8; 128];
    let path = resolve_path(path, &mut resolved);
    let mut buffer = [0u8; 128];
    let length = path.len().min(127);
    buffer[..length].copy_from_slice(&path[..length]);
    syscall3(number, buffer.as_ptr() as u64, 0, 0) as i64
}

fn make_dir(path: &[u8]) {
    if path.is_empty() {
        write(b"mkdir: usage: mkdir <path>\n");
        return;
    }
    match path_call(510, path) {
        0 => {}
        -17 => write(b"mkdir: already exists\n"),
        _ => write(b"mkdir: failed\n"),
    }
}

fn remove_file(path: &[u8], recursive: bool) {
    if path.is_empty() {
        write(b"rm: usage: rm [-r] <path>\n");
        return;
    }
    if !recursive {
        let mut info = [0u8; 144];
        let mut resolved = [0u8; 128];
        let target = resolve_path(path, &mut resolved);
        if syscall3(4, target.as_ptr() as u64, info.as_mut_ptr() as u64, 0) as i64 >= 0 {
            let mode = u32::from_le_bytes(info[24..28].try_into().unwrap());
            if mode & 0o040000 != 0 {
                write(b"rm: is a directory (use rm -r)\n");
                return;
            }
        }
    }
    let mut resolved = [0u8; 128];
    let target = resolve_path(path, &mut resolved);
    let mut buffer = [0u8; 128];
    let length = target.len().min(127);
    buffer[..length].copy_from_slice(&target[..length]);
    match syscall3(509, buffer.as_ptr() as u64, recursive as u64, 0) as i64 {
        0 => {}
        -30 => write(b"rm: no such file (base files are read-only)\n"),
        _ => write(b"rm: failed\n"),
    }
}

fn copy_file(source: &[u8], target: &[u8]) {
    if source.is_empty() || target.is_empty() {
        write(b"cp: usage: cp <source> <target>\n");
        return;
    }
    let fd = open(source);
    if fd < 0 {
        write(b"cp: no such file\n");
        return;
    }
    let mut buffer = [0u8; 4096];
    let mut length = 0usize;
    loop {
        let count = syscall3(0, fd as u64, buffer[length..].as_mut_ptr() as u64, (buffer.len() - length) as u64) as i64;
        if count <= 0 || length >= buffer.len() {
            break;
        }
        length += count as usize;
    }
    close(fd as u64);
    let mut resolved = [0u8; 128];
    let target = resolve_path(target, &mut resolved);
    let mut name = [0u8; 128];
    let n = target.len().min(127);
    name[..n].copy_from_slice(&target[..n]);
    let result = syscall3(508, name.as_ptr() as u64, buffer.as_ptr() as u64, length as u64) as i64;
    if result == 0 {
        write(b"cp: copied ");
        write_dec(length as u64);
        write(b" bytes\n");
    } else {
        write(b"cp: write failed\n");
    }
}

fn join_path(base: &[u8], name: &[u8], out: &mut [u8; 128]) -> usize {
    let n = base.len().min(120);
    out[..n].copy_from_slice(&base[..n]);
    let mut used = n;
    if used > 1 {
        out[used] = b'/';
        used += 1;
    }
    let m = name.len().min(128 - used);
    out[used..used + m].copy_from_slice(&name[..m]);
    used + m
}

fn copy_tree(source: &[u8], target: &[u8], depth: usize) {
    if depth > 4 {
        return;
    }
    let fd = open(source);
    if fd < 0 {
        write(b"cp: no such file\n");
        return;
    }
    let mut buffer = [0u8; 512];
    loop {
        let count = syscall3(217, fd as u64, buffer.as_mut_ptr() as u64, buffer.len() as u64) as i64;
        if count <= 0 {
            break;
        }
        let mut at = 0usize;
        while at + 19 <= count as usize {
            let record = &buffer[at..count as usize];
            let name_len = u16::from_le_bytes([record[16], record[17]]) as usize;
            let kind = record[18];
            let mut end = 19;
            while end < record.len() && record[end] != 0 {
                end += 1;
            }
            let name = &record[19..end];
            let mut from = [0u8; 128];
            let from_len = join_path(source, name, &mut from);
            let mut to = [0u8; 128];
            let to_len = join_path(target, name, &mut to);
            if kind == 4 {
                let _ = path_call(510, &to[..to_len]);
                copy_tree(&from[..from_len], &to[..to_len], depth + 1);
            } else {
                let mut source_buffer = [0u8; 128];
                source_buffer[..from_len].copy_from_slice(&from[..from_len]);
                let file = open(&source_buffer[..from_len]);
                if file >= 0 {
                    let mut data = [0u8; 4096];
                    let mut length = 0usize;
                    loop {
                        let read = syscall3(0, file as u64, data[length..].as_mut_ptr() as u64, (data.len() - length) as u64) as i64;
                        if read <= 0 || length >= data.len() {
                            break;
                        }
                        length += read as usize;
                    }
                    close(file as u64);
                    let mut target_buffer = [0u8; 128];
                    target_buffer[..to_len].copy_from_slice(&to[..to_len]);
                    let _ = syscall3(508, target_buffer.as_ptr() as u64, data.as_ptr() as u64, length as u64);
                }
            }
            at += name_len.max(1);
        }
    }
    close(fd as u64);
}

fn move_file(source: &[u8], target: &[u8]) {
    if source.is_empty() || target.is_empty() {
        write(b"mv: usage: mv <source> <target>\n");
        return;
    }
    let mut info = [0u8; 144];
    let mut resolved = [0u8; 128];
    let from = resolve_path(source, &mut resolved);
    let is_dir = syscall3(4, from.as_ptr() as u64, info.as_mut_ptr() as u64, 0) as i64 >= 0
        && u32::from_le_bytes(info[24..28].try_into().unwrap()) & 0o040000 != 0;
    if is_dir {
        copy_tree(source, target, 0);
        let _ = syscall3(509, from.as_ptr() as u64, 1, 0);
    } else {
        copy_file(source, target);
        let _ = syscall3(509, from.as_ptr() as u64, 0, 0);
    }
}

fn pkg_call(number: u64, name: &[u8]) -> i64 {
    let mut buffer = [0u8; 64];
    let length = name.len().min(63);
    buffer[..length].copy_from_slice(&name[..length]);
    syscall3(number, buffer.as_ptr() as u64, 0, 0) as i64
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut buffer = [0u8; 128];
    unsafe {
        CWD[0] = b'/';
        CWD_LEN = 1;
    }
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

        let (command, argument) = match trimmed.iter().position(|&byte| byte == b' ') {
            Some(position) => (&trimmed[..position], &trimmed[position + 1..]),
            None => (trimmed, &b""[..]),
        };

        if trimmed.contains(&b'|') {
            run_pipeline(trimmed);
            continue;
        }
        if command == b"exit" {
            write(b"[bye]\n");
            break;
        }
        if command == b"help" {
            write(b"[help] ls, cat <file>, echo, ls, cat, ps, free, df, fetch <host>/<path>, cd, pwd, mkdir, rm, cp, mv, pkg list|update|search|install|remove, help, exit\n");
            continue;
        }
        if command == b"echo" {
            if let Some(rest) = argument.strip_prefix(b"-n ") {
                write(rest);
            } else {
                write(argument);
                write(b"\n");
            }
            continue;
        }
        if command == b"free" {
            free_command();
            continue;
        }
        if command == b"df" {
            df_command();
            continue;
        }
        if command == b"cd" {
            change_dir(argument);
            continue;
        }
        if command == b"sh" {
            if argument.is_empty() {
                write(b"sh: usage: sh <script>\n");
            } else {
                let mut resolved = [0u8; 128];
                let target = resolve_path(argument, &mut resolved);
                let mut path_buffer = [0u8; 128];
                let n = target.len().min(127);
                path_buffer[..n].copy_from_slice(&target[..n]);
                run_script(&path_buffer[..n]);
            }
            continue;
        }
        if command == b"pwd" {
            write(cwd());
            write(b"\n");
            continue;
        }
        if command == b"ls" {
            if let Some(rest) = argument.strip_prefix(b"-l ") {
                let mut resolved = [0u8; 128];
                let target = resolve_path(rest, &mut resolved);
                list_dir_long(target);
            } else if argument == b"-l" {
                list_dir_long(cwd());
            } else {
                list_dir(if argument.is_empty() { cwd() } else { argument });
            }
            continue;
        }
        if command == b"cat" {
            let (tokens, token_count) = tokenize(argument);
            if token_count == 0 {
                cat(argument);
            } else {
                for token in tokens.iter().take(token_count) {
                    cat(token);
                }
            }
            continue;
        }
        if command == b"ps" {
            ps();
            continue;
        }
        if command == b"fetch" {
            fetch(argument);
            continue;
        }
        if command == b"mkdir" {
            make_dir(argument);
            continue;
        }
        if command == b"rm" {
            let recursive = argument.starts_with(b"-r ") || argument.starts_with(b"-rf ");
            let target = if recursive { &argument[argument.iter().position(|b| *b == b' ').unwrap_or(0) + 1..] } else { argument };
            remove_file(target, recursive);
            continue;
        }
        if command == b"cp" {
            let (source, target) = split_words(argument);
            if let Some(rest) = source.strip_prefix(b"-r") {
                let (source, target) = if rest.is_empty() { split_words(target) } else { (rest, target) };
                copy_tree(source, target, 0);
            } else {
                copy_file(source, target);
            }
            continue;
        }
        if command == b"mv" {
            let (source, target) = split_words(argument);
            move_file(source, target);
            continue;
        }
        if command == b"pkg" {
            pkg(argument);
            continue;
        }

        if external(command, argument) {
            continue;
        }
        write(command);
        write(b": command not found (try: pkg update, pkg install busybox-static)\n");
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



