//! Minimal read-only ramfs plus a small file-descriptor table.
//!
//! Paths are absolute; directories are inferred from the entry table. This is enough for
//! `ls`, `cat` and `ps` in the user shell; a real VFS replaces it later.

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
        data: b"TinyOS ramfs\nEvery file here is read-only for now.\n",
    },
    Entry { path: "/etc", is_dir: true, data: b"" },
    Entry {
        path: "/etc/motd",
        is_dir: false,
        data: b"Welcome to TinyOS.\n",
    },
    Entry { path: "/bin", is_dir: true, data: b"" },
];

#[derive(Clone, Copy)]
pub struct FileDescriptor {
    pub used: bool,
    pub entry: usize,
    pub offset: usize,
    pub is_dir: bool,
}

const EMPTY_FD: FileDescriptor = FileDescriptor {
    used: false,
    entry: 0,
    offset: 0,
    is_dir: false,
};

static mut FDS: [FileDescriptor; 16] = [EMPTY_FD; 16];

pub fn lookup(path: &str) -> Option<usize> {
    ENTRIES.iter().position(|entry| entry.path == path)
}

pub fn entry(index: usize) -> &'static Entry {
    &ENTRIES[index]
}

pub unsafe fn open(path: &str) -> i64 {
    let index = match lookup(path) {
        Some(index) => index,
        None => return -2, // ENOENT
    };
    let mut fd = 3usize;
    while fd < FDS.len() {
        if !FDS[fd].used {
            FDS[fd] = FileDescriptor {
                used: true,
                entry: index,
                offset: 0,
                is_dir: ENTRIES[index].is_dir,
            };
            return fd as i64;
        }
        fd += 1;
    }
    -24 // EMFILE
}

pub unsafe fn close(fd: usize) -> i64 {
    if fd < 3 || fd >= FDS.len() || !FDS[fd].used {
        return -9; // EBADF
    }
    FDS[fd] = EMPTY_FD;
    0
}

pub unsafe fn read(fd: usize, buffer: *mut u8, length: usize) -> i64 {
    if fd < 3 || fd >= FDS.len() || !FDS[fd].used || FDS[fd].is_dir {
        return -9;
    }
    let file = &FDS[fd];
    let data = ENTRIES[file.entry].data;
    if file.offset >= data.len() {
        return 0;
    }
    let available = data.len() - file.offset;
    let count = available.min(length);
    core::ptr::copy_nonoverlapping(
        data.as_ptr().add(file.offset),
        buffer,
        count,
    );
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

/// Emits linux_dirent64 records for a directory fd. Returns bytes written, 0 at end.
pub unsafe fn getdents(fd: usize, buffer: *mut u8, length: usize) -> i64 {
    if fd < 3 || fd >= FDS.len() || !FDS[fd].used || !FDS[fd].is_dir {
        return -9;
    }
    let directory = ENTRIES[FDS[fd].entry].path;
    let mut written = 0usize;
    let mut index = FDS[fd].offset;
    while index < ENTRIES.len() {
        let candidate = &ENTRIES[index];
        if parent_matches(directory, candidate.path) {
            let name = candidate.path.rsplit('/').next().unwrap_or("");
            let name_length = name.len();
            let record_length = (19 + name_length + 1 + 7) & !7;
            if written + record_length > length {
                break;
            }
            let record = buffer.add(written);
            core::ptr::write_volatile(record as *mut u64, (index + 1) as u64);
            core::ptr::write_volatile(record.add(8) as *mut u64, 0);
            core::ptr::write_volatile(record.add(16) as *mut u16, record_length as u16);
            core::ptr::write_volatile(record.add(18), if candidate.is_dir { 4u8 } else { 8u8 });
            let mut byte = 0usize;
            while byte < name_length {
                core::ptr::write_volatile(record.add(19 + byte), name.as_bytes()[byte]);
                byte += 1;
            }
            core::ptr::write_volatile(record.add(19 + name_length), 0u8);
            written += record_length;
            FDS[fd].offset = index + 1;
        }
        index += 1;
    }
    written as i64
}

/// Fake process table: one entry for the shell. `ps` reads it through a syscall.
pub unsafe fn processes(buffer: *mut u8, length: usize) -> i64 {
    let text = b"  PID  STATE  NAME\n    1  run    sh\n";
    let count = text.len().min(length);
    core::ptr::copy_nonoverlapping(text.as_ptr(), buffer, count);
    count as i64
}
