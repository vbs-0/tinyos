//! Read-only ramfs, a writable overlay for installed packages, and a small package repo.
//!
//! The repo is local (design fallback for M3): `pkg install <name>` copies a package's
//! file into the overlay, `pkg remove` deletes it. A network mirror replaces this later.

pub struct Entry {
    pub path: &'static str,
    pub is_dir: bool,
    pub data: &'static [u8],
}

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
    path: &'static str,
    data: &'static [u8],
}

const EMPTY_OVERLAY: OverlayEntry = OverlayEntry {
    used: false,
    path: "",
    data: b"",
};

static mut OVERLAY: [OverlayEntry; 8] = [EMPTY_OVERLAY; 8];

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

unsafe fn find(path: &str) -> Option<(u8, usize, bool)> {
    if let Some(index) = ENTRIES.iter().position(|entry| entry.path == path) {
        return Some((0, index, ENTRIES[index].is_dir));
    }
    let mut index = 0usize;
    while index < OVERLAY.len() {
        if OVERLAY[index].used && OVERLAY[index].path == path {
            return Some((1, index, false));
        }
        index += 1;
    }
    None
}

unsafe fn data_of(kind: u8, index: usize) -> &'static [u8] {
    if kind == 0 {
        ENTRIES[index].data
    } else {
        OVERLAY[index].data
    }
}

pub unsafe fn open(path: &str) -> i64 {
    let (kind, index, is_dir) = match find(path) {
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
    if FDS[fd].kind != 0 {
        return -9;
    }
    let directory = ENTRIES[FDS[fd].index].path;
    let mut written = 0usize;
    let mut cursor = FDS[fd].offset;
    let total = ENTRIES.len() + OVERLAY.len();
    while cursor < total {
        let (name, is_dir) = if cursor < ENTRIES.len() {
            let entry = &ENTRIES[cursor];
            if !parent_matches(directory, entry.path) {
                cursor += 1;
                continue;
            }
            (entry.path.rsplit('/').next().unwrap_or(""), entry.is_dir)
        } else {
            let entry = &OVERLAY[cursor - ENTRIES.len()];
            if !entry.used || !parent_matches(directory, entry.path) {
                cursor += 1;
                continue;
            }
            (entry.path.rsplit('/').next().unwrap_or(""), false)
        };

        let record_length = (19 + name.len() + 1 + 7) & !7;
        if written + record_length > length {
            break;
        }
        let record = buffer.add(written);
        core::ptr::write_volatile(record as *mut u64, (cursor + 1) as u64);
        core::ptr::write_volatile(record.add(8) as *mut u64, 0);
        core::ptr::write_volatile(record.add(16) as *mut u16, record_length as u16);
        core::ptr::write_volatile(record.add(18), if is_dir { 4u8 } else { 8u8 });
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
    let text = b"  PID  STATE  NAME\n    1  run    sh\n";
    let count = text.len().min(length);
    core::ptr::copy_nonoverlapping(text.as_ptr(), buffer, count);
    count as i64
}

unsafe fn installed(path: &str) -> bool {
    let mut index = 0usize;
    while index < OVERLAY.len() {
        if OVERLAY[index].used && OVERLAY[index].path == path {
            return true;
        }
        index += 1;
    }
    false
}

pub unsafe fn package_list(buffer: *mut u8, length: usize) -> i64 {
    let mut text = [0u8; 256];
    let mut written = 0usize;
    let mut package_index = 0usize;
    while package_index < PACKAGES.len() && written < text.len() {
        let package = &PACKAGES[package_index];
        for byte in package.name.as_bytes() {
            if written < text.len() {
                text[written] = *byte;
                written += 1;
            }
        }
        if installed(package.path) {
            for byte in b" [installed]" {
                if written < text.len() {
                    text[written] = *byte;
                    written += 1;
                }
            }
        }
        if written < text.len() {
            text[written] = b'\n';
            written += 1;
        }
        package_index += 1;
    }
    let count = written.min(length);
    core::ptr::copy_nonoverlapping(text.as_ptr(), buffer, count);
    count as i64
}

pub unsafe fn package_install(name: &str) -> i64 {
    let package = match PACKAGES.iter().find(|package| package.name == name) {
        Some(package) => package,
        None => return -2,
    };
    if installed(package.path) {
        return 0;
    }
    let mut slot = 0usize;
    while slot < OVERLAY.len() {
        if !OVERLAY[slot].used {
            OVERLAY[slot] = OverlayEntry {
                used: true,
                path: package.path,
                data: package.data,
            };
            return 0;
        }
        slot += 1;
    }
    -28 // ENOSPC
}

pub unsafe fn package_remove(name: &str) -> i64 {
    let package = match PACKAGES.iter().find(|package| package.name == name) {
        Some(package) => package,
        None => return -2,
    };
    let mut slot = 0usize;
    while slot < OVERLAY.len() {
        if OVERLAY[slot].used && OVERLAY[slot].path == package.path {
            OVERLAY[slot] = EMPTY_OVERLAY;
            return 0;
        }
        slot += 1;
    }
    -2
}

