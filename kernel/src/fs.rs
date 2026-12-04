//! Read-only ramfs, a writable overlay for installed packages, and a small package repo.
//!
//! The repo is local (design fallback for M3): `pkg install <name>` copies a package's
//! file into the overlay, `pkg remove` deletes it. A network mirror replaces this later.

pub struct Entry {
    pub path: &'static str,
    pub is_dir: bool,
    pub data: &'static [u8],
}

pub const TTY_PATH: &str = "/dev/tty";
const TTY_INO: u64 = 2;
const TTY_MODE: u32 = 0o020620;

static ENTRIES: &[Entry] = &[
    Entry { path: "/", is_dir: true, data: b"" },
    Entry {
        path: "/README",
        is_dir: false,
        data: b"TinyOS ramfs\nEvery base file here is read-only.\n",
    },
    Entry { path: "/etc", is_dir: true, data: b"" },
    Entry {
        path: "/etc/motd",
        is_dir: false,
        data: b"Welcome to TinyOS.\n",
    },
    Entry { path: "/bin", is_dir: true, data: b"" },
    Entry { path: "/usr", is_dir: true, data: b"" },
    Entry { path: "/usr/lib", is_dir: true, data: b"" },
    // TinyOS's SDL 1.2: draws into a program window (see gfx.rs). Base entries win over the
    // package store, so installing netsurf-framebuffer still runs this instead of sdl12-compat.
    Entry { path: "/usr/lib/libSDL-1.2.so.0", is_dir: false, data: include_bytes!("../assets/libSDL-1.2.so.0") },
    // The tinyweb browser engine in a window (apps/tinyweb): run `tinyweb <url>`.
    Entry { path: "/bin/tinyweb", is_dir: false, data: include_bytes!("../assets/tinyweb") },
    Entry { path: "/proc", is_dir: true, data: b"" },
    Entry { path: "/dev", is_dir: true, data: b"" },
    Entry { path: TTY_PATH, is_dir: false, data: b"" },
];

pub struct Package {
    pub name: &'static str,
    pub path: &'static str,
    pub data: &'static [u8],
}

static PACKAGES: &[Package] = &[
    Package {
        name: "hello",
        path: "/bin/hello",
        data: b"#!/bin/sh\necho hello from a TinyOS package\n",
    },
    Package {
        name: "motd2",
        path: "/etc/motd2",
        data: b"second motd, installed from the local repo\n",
    },
];

#[derive(Clone, Copy)]
struct OverlayEntry {
    used: bool,
    is_dir: bool,
    link: bool,
    path: &'static str,
    owner: &'static str,
    data: &'static [u8],
}

const EMPTY_OVERLAY: OverlayEntry = OverlayEntry {
    used: false,
    is_dir: false,
    link: false,
    path: "",
    owner: "",
    data: b"",
};

const OVERLAY_SLOTS: usize = 8192;
static mut OVERLAY: [OverlayEntry; OVERLAY_SLOTS] = [EMPTY_OVERLAY; OVERLAY_SLOTS];

/// Package files live in an arena grown in chunks from the frame allocator instead of one
/// 96 MB static array, so an idle system holds only what the installed packages need.
const ARENA_CAP: usize = 96 * 1024 * 1024;
const ARENA_CHUNK: usize = 8 * 1024 * 1024;
const ARENA_MAX_CHUNKS: usize = 40;
static mut ARENA_BASE: [u64; ARENA_MAX_CHUNKS] = [0; ARENA_MAX_CHUNKS];
static mut ARENA_SIZES: [usize; ARENA_MAX_CHUNKS] = [0; ARENA_MAX_CHUNKS];
static mut ARENA_FILL: [usize; ARENA_MAX_CHUNKS] = [0; ARENA_MAX_CHUNKS];
static mut ARENA_CHUNKS: usize = 0;
static mut ARENA_RESERVED: usize = 0;
static mut ARENA_USED: usize = 0;

unsafe fn arena_alloc(length: usize) -> Option<&'static mut [u8]> {
    let need = (length + 7) & !7;
    if ARENA_CHUNKS > 0 {
        let last = ARENA_CHUNKS - 1;
        if ARENA_FILL[last] + need <= ARENA_SIZES[last] {
            let at = ARENA_BASE[last] + ARENA_FILL[last] as u64;
            ARENA_FILL[last] += need;
            ARENA_USED += need;
            return Some(core::slice::from_raw_parts_mut(at as *mut u8, length));
        }
    }
    let size = ARENA_CHUNK.max((need + 4095) & !4095);
    if ARENA_CHUNKS == ARENA_MAX_CHUNKS || ARENA_RESERVED + size > ARENA_CAP {
        return None;
    }
    let base = crate::memory::alloc_contiguous(size / 4096)?;
    ARENA_BASE[ARENA_CHUNKS] = base;
    ARENA_SIZES[ARENA_CHUNKS] = size;
    ARENA_FILL[ARENA_CHUNKS] = need;
    ARENA_CHUNKS += 1;
    ARENA_RESERVED += size;
    ARENA_USED += need;
    Some(core::slice::from_raw_parts_mut(base as *mut u8, length))
}

unsafe fn arena_str(text: &str) -> Option<&'static str> {
    let slot = arena_alloc(text.len())?;
    slot.copy_from_slice(text.as_bytes());
    Some(core::str::from_utf8_unchecked(slot))
}

pub fn arena_free() -> usize {
    unsafe { ARENA_CAP - ARENA_USED }
}

pub fn arena_capacity() -> usize {
    ARENA_CAP
}

unsafe fn overlay_find(path: &str) -> Option<usize> {
    (0..OVERLAY_SLOTS).find(|&slot| OVERLAY[slot].used && OVERLAY[slot].path == path)
}

/// Adds or replaces an overlay entry, copying path, owner and data into the arena.
pub unsafe fn overlay_add(path: &str, owner: &str, data: &[u8], is_dir: bool) -> Result<(), i64> {
    if is_dir && find(path).is_some() {
        return Ok(());
    }
    let slot = match overlay_find(path) {
        Some(slot) => slot,
        None => (0..OVERLAY_SLOTS).find(|&slot| !OVERLAY[slot].used).ok_or(-28i64)?,
    };
    let path = arena_str(path).ok_or(-28i64)?;
    let owner = arena_str(owner).ok_or(-28i64)?;
    let stored = arena_alloc(data.len()).ok_or(-28i64)?;
    stored.copy_from_slice(data);
    OVERLAY[slot] = OverlayEntry { used: true, is_dir, link: false, path, owner, data: stored };
    Ok(())
}

/// Adds a symlink entry; the target is kept as the entry's data.
pub unsafe fn overlay_add_link(path: &str, owner: &str, target: &[u8]) -> Result<(), i64> {
    let slot = match overlay_find(path) {
        Some(slot) => slot,
        None => (0..OVERLAY_SLOTS).find(|&slot| !OVERLAY[slot].used).ok_or(-28i64)?,
    };
    let path = arena_str(path).ok_or(-28i64)?;
    let owner = arena_str(owner).ok_or(-28i64)?;
    let stored = arena_alloc(target.len()).ok_or(-28i64)?;
    stored.copy_from_slice(target);
    OVERLAY[slot] = OverlayEntry { used: true, is_dir: false, link: true, path, owner, data: stored };
    Ok(())
}

fn normalize(path: &str, out: &mut [u8; 128]) -> Option<usize> {
    let mut used = 0usize;
    if path.starts_with('/') {
        out[0] = b'/';
        used = 1;
    }
    for part in path.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            while used > 0 && out[used - 1] != b'/' {
                used -= 1;
            }
            if used > 0 {
                used -= 1;
            }
            continue;
        }
        if used > 0 && out[used - 1] != b'/' {
            out[used] = b'/';
            used += 1;
        }
        if used + part.len() > out.len() {
            return None;
        }
        out[used..used + part.len()].copy_from_slice(part.as_bytes());
        used += part.len();
    }
    Some(used)
}

/// Resolves `path`, following symlinks (up to eight hops).
unsafe fn resolve(path: &str) -> Option<(u8, usize, bool)> {
    let mut current = [0u8; 128];
    let mut length = normalize(path, &mut current)?;
    if length == 0 {
        current[0] = b'/';
        length = 1;
    }
    let mut hops = 0;
    loop {
        let text = core::str::from_utf8(&current[..length]).ok()?;
        let (kind, index, is_dir) = find(text)?;
        if kind != 1 || !OVERLAY[index].link {
            return Some((kind, index, is_dir));
        }
        hops += 1;
        if hops > 8 {
            return None;
        }
        let target = OVERLAY[index].data;
        let mut combined = [0u8; 128];
        let mut used = 0usize;
        if !target.starts_with(b"/") {
            let mut cut = length;
            while cut > 0 && current[cut - 1] != b'/' {
                cut -= 1;
            }
            used = cut;
        }
        combined[..used].copy_from_slice(&current[..used]);
        let target = core::str::from_utf8(target).ok()?;
        if target.len() > 128 - used {
            return None;
        }
        combined[used..used + target.len()].copy_from_slice(target.as_bytes());
        let joined = core::str::from_utf8(&combined[..used + target.len()]).ok()?;
        length = normalize(joined, &mut current)?;
    }
}

/// Creates every missing ancestor directory of `path` (owner "", never removed by pkg remove).
pub unsafe fn overlay_mkdirs(path: &str) -> Result<(), i64> {
    let mut end = 1usize;
    while let Some(offset) = path[end..].find('/') {
        let directory = &path[..end + offset];
        if find(directory).is_none() {
            overlay_add(directory, "", b"", true)?;
        }
        end += offset + 1;
    }
    Ok(())
}

pub unsafe fn overlay_remove_owner(owner: &str) -> usize {
    let mut removed = 0usize;
    let mut slot = 0usize;
    while slot < OVERLAY_SLOTS {
        if OVERLAY[slot].used && OVERLAY[slot].owner == owner && !owner.is_empty() {
            OVERLAY[slot] = EMPTY_OVERLAY;
            removed += 1;
        }
        slot += 1;
    }
    removed
}

pub unsafe fn debug_overlay() {
    let mut shown = 0;
    let mut slot = 0usize;
    while slot < OVERLAY_SLOTS && shown < 6 {
        if OVERLAY[slot].used {
            crate::serial::write_str("ovl: ");
            crate::serial::write_str(OVERLAY[slot].path);
            crate::serial::write_str(if OVERLAY[slot].is_dir { " (dir)\n" } else { "\n" });
            shown += 1;
        }
        slot += 1;
    }
}

pub unsafe fn overlay_count() -> usize {
    (0..OVERLAY_SLOTS).filter(|&slot| OVERLAY[slot].used).count()
}

/// Calls `visit(path, data, is_dir, is_link, owner)` for every overlay entry.
pub unsafe fn for_each_all(mut visit: impl FnMut(&str, &[u8], bool, bool, &str)) {
    let mut slot = 0usize;
    while slot < OVERLAY_SLOTS {
        let entry = OVERLAY[slot];
        if entry.used && (!entry.owner.is_empty() || entry.is_dir) {
            visit(entry.path, entry.data, entry.is_dir, entry.link, entry.owner);
        }
        slot += 1;
    }
}

/// Calls `visit(path, data, is_dir, is_link)` for every overlay entry owned by `owner`.
pub unsafe fn for_each_owned(owner: &str, mut visit: impl FnMut(&str, &[u8], bool, bool)) {
    let mut slot = 0usize;
    while slot < OVERLAY_SLOTS {
        let entry = OVERLAY[slot];
        if entry.used && !owner.is_empty() && entry.owner == owner {
            visit(entry.path, entry.data, entry.is_dir, entry.link);
        }
        slot += 1;
    }
}

pub unsafe fn overlay_has_owner(owner: &str) -> bool {
    (0..OVERLAY_SLOTS).any(|slot| OVERLAY[slot].used && OVERLAY[slot].owner == owner)
}

#[derive(Clone, Copy)]
struct FileDescriptor {
    used: bool,
    kind: u8, // 0 = base entry, 1 = overlay
    index: usize,
    offset: usize,
    is_dir: bool,
}

const EMPTY_FD: FileDescriptor = FileDescriptor {
    used: false,
    kind: 0,
    index: 0,
    offset: 0,
    is_dir: false,
};

static mut FDS: [FileDescriptor; 16] = [EMPTY_FD; 16];

static PROC: [&str; 4] = ["/proc/meminfo", "/proc/uptime", "/proc/version", "/proc/mounts"];
static mut PROC_BUFFER: [u8; 512] = [0; 512];

fn put(buffer: &mut [u8], at: &mut usize, bytes: &[u8]) {
    for byte in bytes {
        if *at < buffer.len() {
            buffer[*at] = *byte;
            *at += 1;
        }
    }
}

fn put_dec(buffer: &mut [u8], at: &mut usize, mut value: u64) {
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
    put(buffer, at, &digits[index..]);
}

unsafe fn proc_text(index: usize) -> &'static [u8] {
    let buffer = &mut *(&raw mut PROC_BUFFER);
    let mut at = 0usize;
    match index {
        0 => {
            let free = crate::memory::free_frames() * 4;
            let total = free + crate::memory::image_bytes() / 1024;
            put(buffer, &mut at, b"MemTotal: ");
            put_dec(buffer, &mut at, total);
            put(buffer, &mut at, b" kB\nMemFree: ");
            put_dec(buffer, &mut at, free);
            put(buffer, &mut at, b" kB\nMemAvailable: ");
            put_dec(buffer, &mut at, free);
            put(buffer, &mut at, b" kB\nBuffers: 0 kB\nCached: 0 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n");
        }
        1 => {
            let up = crate::apic::ticks() / 100;
            put_dec(buffer, &mut at, up);
            put(buffer, &mut at, b".00 ");
            put_dec(buffer, &mut at, up);
            put(buffer, &mut at, b".00\n");
        }
        2 => put(buffer, &mut at, b"Linux version 6.0.0-tinyos (kernel@tinyos) #1 x86_64\n"),
        _ => put(buffer, &mut at, b"ramfs / ramfs rw 0 0\n"),
    }
    &buffer[..at]
}
unsafe fn find(path: &str) -> Option<(u8, usize, bool)> {
    if let Some(index) = PROC.iter().position(|candidate| *candidate == path) {
        return Some((2, index, false));
    }
    if let Some(index) = ENTRIES.iter().position(|entry| entry.path == path) {
        return Some((0, index, ENTRIES[index].is_dir));
    }
    let mut index = 0usize;
    while index < OVERLAY.len() {
        if OVERLAY[index].used && OVERLAY[index].path == path {
            return Some((1, index, OVERLAY[index].is_dir));
        }
        index += 1;
    }
    None
}

unsafe fn data_of(kind: u8, index: usize) -> &'static [u8] {
    match kind {
        0 => ENTRIES[index].data,
        2 => proc_text(index),
        _ => OVERLAY[index].data,
    }
}

pub unsafe fn open(path: &str) -> i64 {
    let (kind, index, is_dir) = match resolve(path) {
        Some(found) => found,
        None => return -2,
    };
    let mut fd = 3usize;
    while fd < FDS.len() {
        if !FDS[fd].used {
            FDS[fd] = FileDescriptor {
                used: true,
                kind,
                index,
                offset: 0,
                is_dir,
            };
            return fd as i64;
        }
        fd += 1;
    }
    -24
}

pub unsafe fn close(fd: usize) -> i64 {
    if fd < 3 || fd >= FDS.len() || !FDS[fd].used {
        return -9;
    }
    FDS[fd] = EMPTY_FD;
    0
}

fn tty_entry(kind: u8, index: usize) -> bool {
    kind == 0 && ENTRIES[index].path == TTY_PATH
}

pub unsafe fn is_tty(fd: usize) -> bool {
    fd < 3 || (fd < FDS.len() && FDS[fd].used && tty_entry(FDS[fd].kind, FDS[fd].index))
}

pub unsafe fn read(fd: usize, buffer: *mut u8, length: usize) -> i64 {
    if fd < 3 || fd >= FDS.len() || !FDS[fd].used || FDS[fd].is_dir {
        return -9;
    }
    let file = FDS[fd];
    let data = data_of(file.kind, file.index);
    if file.offset >= data.len() {
        return 0;
    }
    let count = (data.len() - file.offset).min(length);
    core::ptr::copy_nonoverlapping(data.as_ptr().add(file.offset), buffer, count);
    FDS[fd].offset += count;
    count as i64
}

fn parent_matches(directory: &str, path: &str) -> bool {
    if path == directory {
        return false;
    }
    let remainder = match path.strip_prefix(directory) {
        Some(remainder) => remainder,
        None => return false,
    };
    let remainder = if directory == "/" {
        remainder
    } else {
        match remainder.strip_prefix('/') {
            Some(remainder) => remainder,
            None => return false,
        }
    };
    !remainder.is_empty() && !remainder.contains('/')
}

pub unsafe fn getdents(fd: usize, buffer: *mut u8, length: usize) -> i64 {
    if fd < 3 || fd >= FDS.len() || !FDS[fd].used || !FDS[fd].is_dir {
        return -9;
    }
    let directory = match FDS[fd].kind {
        0 => ENTRIES[FDS[fd].index].path,
        2 => "/proc",
        _ => OVERLAY[FDS[fd].index].path,
    };
    let mut written = 0usize;
    let mut cursor = FDS[fd].offset;
    let total = ENTRIES.len() + OVERLAY.len() + PROC.len();
    while cursor < total {
        if cursor >= ENTRIES.len() + OVERLAY.len() {
            let path = PROC[cursor - ENTRIES.len() - OVERLAY.len()];
            let name = path.rsplit('/').next().unwrap_or("");
            if !parent_matches(directory, path) {
                cursor += 1;
                continue;
            }
            let record_length = (19 + name.len() + 1 + 7) & !7;
            if written + record_length > length {
                break;
            }
            let record = buffer.add(written);
            core::ptr::write_volatile(record as *mut u64, (cursor + 1) as u64);
            core::ptr::write_volatile(record.add(8) as *mut u64, 0);
            core::ptr::write_volatile(record.add(16) as *mut u16, record_length as u16);
            core::ptr::write_volatile(record.add(18), 8u8);
            let mut byte = 0usize;
            while byte < name.len() {
                core::ptr::write_volatile(record.add(19 + byte), name.as_bytes()[byte]);
                byte += 1;
            }
            core::ptr::write_volatile(record.add(19 + name.len()), 0u8);
            written += record_length;
            FDS[fd].offset = cursor + 1;
            cursor += 1;
            continue;
        }
        let (name, file_type) = if cursor < ENTRIES.len() {
            let entry = &ENTRIES[cursor];
            if !parent_matches(directory, entry.path) {
                cursor += 1;
                continue;
            }
            let file_type = if entry.is_dir { 4 } else if tty_entry(0, cursor) { 2 } else { 8 };
            (entry.path.rsplit('/').next().unwrap_or(""), file_type)
        } else {
            let entry = &OVERLAY[cursor - ENTRIES.len()];
            if !entry.used || !parent_matches(directory, entry.path) {
                cursor += 1;
                continue;
            }
            (entry.path.rsplit('/').next().unwrap_or(""), if entry.is_dir { 4 } else { 8 })
        };

        let record_length = (19 + name.len() + 1 + 7) & !7;
        if written + record_length > length {
            break;
        }
        let record = buffer.add(written);
        core::ptr::write_volatile(record as *mut u64, if file_type == 2 { TTY_INO } else { (cursor + 1) as u64 });
        core::ptr::write_volatile(record.add(8) as *mut u64, 0);
        core::ptr::write_volatile(record.add(16) as *mut u16, record_length as u16);
        core::ptr::write_volatile(record.add(18), file_type);
        let mut byte = 0usize;
        while byte < name.len() {
            core::ptr::write_volatile(record.add(19 + byte), name.as_bytes()[byte]);
            byte += 1;
        }
        core::ptr::write_volatile(record.add(19 + name.len()), 0u8);

        written += record_length;
        FDS[fd].offset = cursor + 1;
        cursor += 1;
    }
    written as i64
}

pub unsafe fn processes(buffer: *mut u8, length: usize) -> i64 {
    use core::fmt::Write;
    struct Out<'a> {
        bytes: &'a mut [u8],
        at: usize,
    }
    impl Write for Out<'_> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            for byte in s.bytes() {
                if self.at < self.bytes.len() {
                    self.bytes[self.at] = byte;
                    self.at += 1;
                }
            }
            Ok(())
        }
    }
    let mut out = Out { bytes: core::slice::from_raw_parts_mut(buffer, length), at: 0 };
    let _ = writeln!(out, "  PID  STATE  CPU%  RSS_KB  NAME").ok();
    for proc in crate::proc::snapshot().into_iter().flatten() {
        let _ = writeln!(out, "{:5}  {:5}  {:3}  {:7}  {}", proc.pid, proc.state, proc.cpu, proc.pages * 4, proc.name).ok();
    }
    out.at as i64
}

pub unsafe fn package_list(buffer: *mut u8, length: usize) -> i64 {
    let mut text = [0u8; 512];
    let mut written = 0usize;
    let mut push = |bytes: &[u8], written: &mut usize| {
        for byte in bytes {
            if *written < text.len() {
                text[*written] = *byte;
                *written += 1;
            }
        }
    };
    for package in PACKAGES.iter() {
        push(package.name.as_bytes(), &mut written);
        if overlay_has_owner(package.name) {
            push(b" [installed]", &mut written);
        }
        push(b"\n", &mut written);
    }
    let mut slot = 0usize;
    while slot < OVERLAY_SLOTS {
        let owner = OVERLAY[slot].owner;
        if OVERLAY[slot].used
            && !owner.is_empty()
            && !PACKAGES.iter().any(|package| package.name == owner)
            && !(0..slot).any(|earlier| OVERLAY[earlier].used && OVERLAY[earlier].owner == owner)
        {
            push(owner.as_bytes(), &mut written);
            push(b" [installed]\n", &mut written);
        }
        slot += 1;
    }
    let count = written.min(length);
    core::ptr::copy_nonoverlapping(text.as_ptr(), buffer, count);
    count as i64
}

pub unsafe fn package_install(name: &str) -> i64 {
    let package = match PACKAGES.iter().find(|package| package.name == name) {
        Some(package) => package,
        None => return crate::apk::install(name),
    };
    if overlay_has_owner(name) {
        return 0;
    }
    match overlay_add(package.path, package.name, package.data, false) {
        Ok(()) => {
            crate::persist::snapshot();
            0
        }
        Err(code) => code,
    }
}

pub unsafe fn package_remove(name: &str) -> i64 {
    if overlay_remove_owner(name) > 0 {
        crate::persist::snapshot();
        0
    } else {
        -2
    }
}

/// Returns the bytes of a regular file (base or overlay).
pub unsafe fn file_data(path: &str) -> Option<&'static [u8]> {
    match resolve(path)? {
        (_, _, true) => None,
        (kind, index, _) if tty_entry(kind, index) => None,
        (kind, index, false) => Some(data_of(kind, index)),
    }
}

unsafe fn stat_entry(kind: u8, index: usize, is_dir: bool) -> (u32, u64) {
    if is_dir {
        (0o040755, 0)
    } else if tty_entry(kind, index) {
        (TTY_MODE, 0)
    } else {
        (0o100755, data_of(kind, index).len() as u64)
    }
}

/// readlink(2): copies a symlink's target into `out` and returns its length; -22 (EINVAL) when the
/// path exists but is not a link, -2 (ENOENT) when it does not exist. musl's realpath() depends on
/// that distinction, and so does every program that looks for its resource files with it.
pub unsafe fn read_link(path: &str, out: *mut u8, length: usize) -> i64 {
    let mut normalized = [0u8; 128];
    let Some(used) = normalize(path, &mut normalized) else { return -36 };
    if let Ok(text) = core::str::from_utf8(&normalized[..used.max(1)]) {
        if let Some((1, index, _)) = find(if used == 0 { "/" } else { text }) {
            if OVERLAY[index].link {
                let target = OVERLAY[index].data;
                let count = target.len().min(length);
                core::ptr::copy_nonoverlapping(target.as_ptr(), out, count);
                return count as i64;
            }
        }
    }
    if resolve(path).is_some() { -22 } else { -2 }
}

/// Returns (st_mode, size) for a path.
pub unsafe fn stat_path(path: &str) -> Option<(u32, u64)> {
    let (kind, index, is_dir) = resolve(path)?;
    Some(stat_entry(kind, index, is_dir))
}

/// A stable, unique inode number per file: musl's loader compares (dev, ino) to decide
/// whether a library is already loaded, so every file must report a different one.
pub unsafe fn ino_of_fd(fd: usize) -> u64 {
    if is_tty(fd) {
        return TTY_INO;
    }
    if fd >= FDS.len() || !FDS[fd].used {
        return 1;
    }
    ((FDS[fd].kind as u64 + 1) << 32) | (FDS[fd].index as u64 + 16)
}

pub unsafe fn ino_of_path(path: &str) -> u64 {
    match resolve(path) {
        Some((kind, index, _)) if tty_entry(kind, index) => TTY_INO,
        Some((kind, index, _)) => ((kind as u64 + 1) << 32) | (index as u64 + 16),
        None => 1,
    }
}

pub unsafe fn stat_fd(fd: usize) -> Option<(u32, u64)> {
    if fd < 3 {
        return Some((TTY_MODE, 0));
    }
    if fd >= FDS.len() || !FDS[fd].used {
        return None;
    }
    let file = FDS[fd];
    Some(stat_entry(file.kind, file.index, file.is_dir))
}

/// Removes an overlay entry (base entries are read-only). Returns 0 or a negative errno.
pub unsafe fn remove_path(path: &str) -> i64 {
    match overlay_find(path) {
        Some(slot) => {
            OVERLAY[slot] = EMPTY_OVERLAY;
            crate::persist::snapshot();
            0
        }
        None => -30,
    }
}

/// Creates a directory (and its parents), owned by "files" so it persists.
/// Removes `path` and, when `recursive`, every overlay entry beneath it.
pub unsafe fn remove_tree(path: &str, recursive: bool) -> i64 {
    if !recursive {
        return remove_path(path);
    }
    let mut removed = 0usize;
    let mut prefix = [0u8; 96];
    let n = path.len().min(94);
    prefix[..n].copy_from_slice(path.as_bytes());
    prefix[n] = b'/';
    let prefix_len = n + 1;
    let mut slot = 0usize;
    while slot < OVERLAY_SLOTS {
        let entry = OVERLAY[slot];
        if entry.used && entry.path.as_bytes().len() > prefix_len && entry.path.as_bytes().starts_with(&prefix[..prefix_len]) {
            OVERLAY[slot] = EMPTY_OVERLAY;
            removed += 1;
        }
        slot += 1;
    }
    if remove_path(path) == 0 {
        removed += 1;
    }
    if removed > 0 {
        crate::persist::snapshot();
        0
    } else {
        -30
    }
}

pub unsafe fn make_dir(path: &str) -> i64 {
    if let Err(code) = overlay_mkdirs(path) {
        return code;
    }
    match overlay_add(path, "files", b"", true) {
        Ok(()) => {
            crate::persist::snapshot();
            0
        }
        Err(code) => code,
    }
}

/// Creates or replaces a file with `data`, owned by "files" so it persists.
pub unsafe fn write_file(path: &str, data: &[u8]) -> i64 {
    if let Err(code) = overlay_mkdirs(path) {
        return code;
    }
    match overlay_add(path, "files", data, false) {
        Ok(()) => {
            crate::persist::snapshot();
            0
        }
        Err(code) => code,
    }
}

pub unsafe fn fd_data(fd: usize) -> Option<&'static [u8]> {
    if fd < 3 || fd >= FDS.len() || !FDS[fd].used || FDS[fd].is_dir {
        return None;
    }
    Some(data_of(FDS[fd].kind, FDS[fd].index))
}

pub unsafe fn lseek(fd: usize, offset: i64, whence: u64) -> i64 {
    if is_tty(fd) || fd >= FDS.len() || !FDS[fd].used || FDS[fd].is_dir {
        return -29;
    }
    let length = data_of(FDS[fd].kind, FDS[fd].index).len() as i64;
    let base = match whence {
        0 => 0,
        1 => FDS[fd].offset as i64,
        2 => length,
        _ => return -22,
    };
    let target = base + offset;
    if target < 0 {
        return -22;
    }
    FDS[fd].offset = target as usize;
    target
}

/// Calls `visit(name, is_dir)` for each direct child of `directory`.
pub unsafe fn list_dir(directory: &str, mut visit: impl FnMut(&str, bool)) {
    for entry in ENTRIES.iter() {
        if parent_matches(directory, entry.path) {
            visit(entry.path.rsplit('/').next().unwrap_or(""), entry.is_dir);
        }
    }
    let mut slot = 0usize;
    while slot < OVERLAY_SLOTS {
        let entry = OVERLAY[slot];
        if entry.used && parent_matches(directory, entry.path) {
            visit(entry.path.rsplit('/').next().unwrap_or(""), entry.is_dir);
        }
        slot += 1;
    }
}