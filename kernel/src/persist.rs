//! Persistent package store: an append-only log on the disk image.
//!
//! Layout: sector 2048 holds a superblock ("TFS1", used sector count). Records follow:
//! a 512-byte header ("REC1", op, path/owner/data lengths, path and owner strings) and the
//! data sectors. Replay at boot re-creates the overlay; installing or removing a package
//! appends the package's entries. There is no compaction yet: when the region fills, the
//! log is reset and the message says so.

use crate::pv;
use crate::serial;
use crate::virtio_blk;

const FS_SECTOR: u64 = 2048;
const MAX_SECTORS: u64 = 500_000;
const RECORD_MAGIC: u32 = u32::from_le_bytes(*b"REC1");
const SUPER_MAGIC: u32 = u32::from_le_bytes(*b"TFS1");

const OP_FILE: u32 = 1;
const OP_DIR: u32 = 2;
const OP_LINK: u32 = 3;
const OP_REMOVE: u32 = 4;

static mut USED: u64 = 0;
static mut READY: bool = false;
static mut HEADER: [u8; 512] = [0; 512];
const DATA_CAP: usize = 16 * 1024 * 1024;
static mut DATA_PTR: *mut u8 = core::ptr::null_mut();

unsafe fn read_sector(sector: u64, out: *mut u8) -> bool {
    if pv::present() {
        pv::read_sector(sector, out)
    } else {
        virtio_blk::read_sector(sector, out)
    }
}

unsafe fn write_sector(sector: u64, data: *const u8) -> bool {
    write_sectors(sector, data, 1)
}

unsafe fn write_sectors(sector: u64, data: *const u8, count: u64) -> bool {
    if pv::present() {
        pv::write_sectors(sector, data, count)
    } else {
        virtio_blk::write_sectors(sector, data, count)
    }
}

unsafe fn write_super() -> bool {
    let mut block = [0u8; 512];
    block[0..4].copy_from_slice(&SUPER_MAGIC.to_le_bytes());
    block[4..12].copy_from_slice(&USED.to_le_bytes());
    write_sector(FS_SECTOR, block.as_ptr())
}

unsafe fn append(op: u32, path: &str, owner: &str, data: &[u8]) -> bool {
    if !READY {
        return false;
    }
    let data_sectors = (data.len() as u64 + 511) / 512;
    if USED + 1 + data_sectors > MAX_SECTORS {
        serial::write_str("persist: store full, resetting the log\n");
        USED = 0;
        if !write_super() {
            return false;
        }
    }
    let mut header = [0u8; 512];
    header[0..4].copy_from_slice(&RECORD_MAGIC.to_le_bytes());
    header[4..8].copy_from_slice(&op.to_le_bytes());
    let path_bytes = path.as_bytes();
    let owner_bytes = owner.as_bytes();
    if path_bytes.len() > 200 || owner_bytes.len() > 200 {
        return false;
    }
    header[8..12].copy_from_slice(&(path_bytes.len() as u32).to_le_bytes());
    header[12..16].copy_from_slice(&(owner_bytes.len() as u32).to_le_bytes());
    header[16..20].copy_from_slice(&(data.len() as u32).to_le_bytes());
    header[32..32 + path_bytes.len()].copy_from_slice(path_bytes);
    let owner_at = 32 + path_bytes.len();
    header[owner_at..owner_at + owner_bytes.len()].copy_from_slice(owner_bytes);

    let sector = FS_SECTOR + 1 + USED;
    if !write_sector(sector, header.as_ptr()) {
        return false;
    }
    let mut written = 0usize;
    while written < data.len() {
        let remaining = data.len() - written;
        if remaining >= 64 * 512 {
            if !write_sectors(sector + 1 + (written / 512) as u64, data.as_ptr().add(written), 64) {
                return false;
            }
            written += 64 * 512;
        } else {
            let mut block = [0u8; 512];
            let count = remaining.min(512);
            block[..count].copy_from_slice(&data[written..written + count]);
            if !write_sector(sector + 1 + (written / 512) as u64, block.as_ptr()) {
                return false;
            }
            written += count;
        }
    }
    USED += 1 + data_sectors;
    write_super()
}

unsafe fn record<'a>(op: u32, path: &str, owner: &str, data: &'a [u8]) -> bool {
    append(op, path, owner, data)
}

/// Replays the log into the overlay. Returns the number of records applied.
pub unsafe fn replay() -> usize {
    static mut LEASE: crate::memory::Lease = crate::memory::Lease::none();
    match LEASE.get(DATA_CAP) {
        Some(buffer) => {
            DATA_PTR = buffer.as_mut_ptr();
            let applied = replay_inner();
            LEASE.release();
            applied
        }
        None => {
            serial::write_str("persist: no memory for the replay buffer\n");
            0
        }
    }
}

unsafe fn replay_inner() -> usize {
    let mut superblock = [0u8; 512];
    if !read_sector(FS_SECTOR, superblock.as_mut_ptr()) {
        serial::write_str("persist: no superblock\n");
        return 0;
    }
    let magic = u32::from_le_bytes(superblock[0..4].try_into().unwrap());
    if magic != SUPER_MAGIC {
        USED = 0;
        READY = true;
        let _ = write_super();
        serial::write_str("persist: formatted a fresh store\n");
        return 0;
    }
    USED = u64::from_le_bytes(superblock[4..12].try_into().unwrap()).min(MAX_SECTORS);
    READY = true;
    serial::write_str("persist: used=");
    serial::write_dec(USED);
    serial::write_str("\n");
    let mut applied = 0usize;
    let mut offset = 0u64;
    while offset < USED {
        let mut header = [0u8; 512];
        if !read_sector(FS_SECTOR + 1 + offset, header.as_mut_ptr()) {
            break;
        }
        let magic = u32::from_le_bytes(header[0..4].try_into().unwrap());
        if magic != RECORD_MAGIC {
            serial::write_str("persist: bad record magic ");
            serial::write_hex(magic as u64);
            serial::write_str(" at ");
            serial::write_dec(FS_SECTOR + 1 + offset);
            serial::write_str("\n");
            break;
        }
        let op = u32::from_le_bytes(header[4..8].try_into().unwrap());
        let path_len = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
        let owner_len = u32::from_le_bytes(header[12..16].try_into().unwrap()) as usize;
        let data_len = u32::from_le_bytes(header[16..20].try_into().unwrap()) as usize;
        if path_len > 200 || owner_len > 200 || data_len > DATA_CAP {
            serial::write_str("persist: record too large ");
            serial::write_dec(data_len as u64);
            serial::write_str("\n");
            break;
        }
        let path = core::str::from_utf8(&header[32..32 + path_len]).unwrap_or("");
        let owner = core::str::from_utf8(&header[32 + path_len..32 + path_len + owner_len]).unwrap_or("");
        let mut copied = 0usize;
        while copied < data_len {
            let mut block = [0u8; 512];
            if !read_sector(FS_SECTOR + 2 + offset + (copied / 512) as u64, block.as_mut_ptr()) {
                return applied;
            }
            let count = (data_len - copied).min(512);
            DATA_PTR.add(copied).copy_from_nonoverlapping(block.as_ptr(), count);
            copied += count;
        }
        let data = core::slice::from_raw_parts(DATA_PTR as *const u8, data_len);
        match op {
            OP_FILE => {
                let _ = crate::fs::overlay_add(path, owner, data, false);
                applied += 1;
            }
            OP_DIR => {
                let _ = crate::fs::overlay_add(path, owner, b"", true);
                applied += 1;
            }
            OP_LINK => {
                let _ = crate::fs::overlay_add_link(path, owner, data);
                applied += 1;
            }
            OP_REMOVE => {
                crate::fs::overlay_remove_owner(owner);
                applied += 1;
            }
            _ => {}
        }
        offset += 1 + (data_len as u64 + 511) / 512;
    }
    serial::write_str("persist: replayed ");
    serial::write_dec(applied as u64);
    serial::write_str(" records\n");
    applied
}

/// Rewrites the whole store from the current overlay (compaction).
pub unsafe fn snapshot() -> bool {
    if !READY {
        return false;
    }
    USED = 0;
    if !write_super() {
        return false;
    }
    let mut count = 0usize;
    crate::fs::for_each_all(|path, data, is_dir, is_link, owner| {
        let ok = if is_link {
            record(OP_LINK, path, owner, data)
        } else if is_dir {
            record(OP_DIR, path, owner, b"")
        } else {
            record(OP_FILE, path, owner, data)
        };
        if ok {
            count += 1;
        }
    });
    serial::write_str("persist: snapshot ");
    serial::write_dec(count as u64);
    serial::write_str(" entries\n");
    count > 0
}

/// Writes every overlay entry owned by `owner` to the log.
pub unsafe fn save_owner(owner: &str) -> bool {
    if !READY {
        return false;
    }
    let mut saved = 0usize;
    crate::fs::for_each_all(|path, data, is_dir, is_link, entry_owner| {
        // Package-owned entries plus the ownerless directories they live in: without the
        // directories, replayed packages have files but no resolvable parent paths.
        if entry_owner != owner && !(is_dir && entry_owner.is_empty()) {
            return;
        }
        let ok = if is_link {
            record(OP_LINK, path, entry_owner, data)
        } else if is_dir {
            record(OP_DIR, path, entry_owner, b"")
        } else {
            record(OP_FILE, path, entry_owner, data)
        };
        if ok {
            saved += 1;
        }
    });
    serial::write_str("persist: saved ");
    serial::write_dec(saved as u64);
    serial::write_str(" entries, used ");
    serial::write_dec(USED);
    serial::write_str("\n");
    saved > 0
}

pub unsafe fn remove_owner(owner: &str) -> bool {
    record(OP_REMOVE, "", owner, b"")
}

pub fn ready() -> bool {
    unsafe { READY }
}
