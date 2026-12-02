//! Alpine package index support: gzip inflate, tar lookup and APKINDEX search.

use miniz_oxide::inflate::core::{decompress, inflate_flags, DecompressorOxide};
use miniz_oxide::inflate::TINFLStatus;

use crate::serial;

pub const BLOB_SIZE: usize = 2 * 1024 * 1024;
pub const INDEX_SIZE: usize = 8 * 1024 * 1024;

pub static mut BLOB: [u8; BLOB_SIZE] = [0; BLOB_SIZE];
pub static mut BLOB_LEN: usize = 0;
static mut INDEX: [u8; INDEX_SIZE] = [0; INDEX_SIZE];
static mut INDEX_RANGE: (usize, usize) = (0, 0);
static mut PACKAGES: usize = 0;
static mut DECOMPRESSOR: Option<DecompressorOxide> = None;

/// Inflates one gzip member into `out`. Returns (bytes consumed from input, bytes written).
pub fn gunzip(input: &[u8], out: &mut [u8]) -> Result<(usize, usize), &'static str> {
    if input.len() < 18 || input[0] != 0x1F || input[1] != 0x8B || input[2] != 8 {
        return Err("not a gzip stream");
    }
    let flags = input[3];
    let mut pos = 10usize;
    if flags & 4 != 0 {
        let extra = u16::from_le_bytes([input[pos], input[pos + 1]]) as usize;
        pos += 2 + extra;
    }
    for bit in [8u8, 16u8] {
        if flags & bit != 0 {
            while pos < input.len() && input[pos] != 0 {
                pos += 1;
            }
            pos += 1;
        }
    }
    if flags & 2 != 0 {
        pos += 2;
    }
    if pos >= input.len() {
        return Err("truncated gzip header");
    }
    unsafe {
        let slot = &mut *(&raw mut DECOMPRESSOR);
        let decompressor = slot.insert(DecompressorOxide::new());
        let (status, used, written) = decompress(
            decompressor,
            &input[pos..],
            out,
            0,
            inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
        );
        match status {
            TINFLStatus::Done => Ok((pos + used + 8, written)),
            TINFLStatus::HasMoreOutput => Err("output buffer too small"),
            _ => Err("inflate failed"),
        }
    }
}

/// Finds a regular file in a tar archive. Returns the (start, end) of its data.
pub fn tar_find(tar: &[u8], wanted: &str) -> Option<(usize, usize)> {
    let mut offset = 0usize;
    while offset + 512 <= tar.len() {
        let header = &tar[offset..offset + 512];
        if header[0] == 0 {
            return None;
        }
        let name_end = header[..100].iter().position(|b| *b == 0).unwrap_or(100);
        let name = core::str::from_utf8(&header[..name_end]).unwrap_or("");
        let mut size = 0usize;
        for byte in &header[124..136] {
            if (b'0'..=b'7').contains(byte) {
                size = size * 8 + (*byte - b'0') as usize;
            }
        }
        let start = offset + 512;
        if name == wanted {
            return Some((start, (start + size).min(tar.len())));
        }
        offset = start + size.div_ceil(512) * 512;
    }
    None
}

fn field<'a>(record: &'a [u8], key: u8) -> &'a [u8] {
    for line in record.split(|b| *b == b'\n') {
        if line.len() >= 2 && line[0] == key && line[1] == b':' {
            return &line[2..];
        }
    }
    &[]
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    needle.is_empty() || haystack.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle))
}

/// Downloads the repository index, inflates it and returns the package count.
pub unsafe fn update(host: &str, path: &str) -> Result<usize, &'static str> {
    let blob = core::slice::from_raw_parts_mut((&raw mut BLOB) as *mut u8, BLOB_SIZE);
    let (status, length) = crate::net::get(host, path, blob)?;
    if status != 200 {
        return Err("repository returned an error status");
    }
    BLOB_LEN = length;
    let index = core::slice::from_raw_parts_mut((&raw mut INDEX) as *mut u8, INDEX_SIZE);
    let mut position = 0usize;
    let (start, end) = loop {
        if position + 18 > length {
            return Err("no APKINDEX in archive");
        }
        let (used, written) = gunzip(&blob[position..length], index)?;
        if let Some(range) = tar_find(&index[..written], "APKINDEX") {
            break range;
        }
        position += used;
    };
    INDEX_RANGE = (start, end);
    PACKAGES = index[start..end].split(|b| b == &b'\n').filter(|l| l.starts_with(b"P:")).count();
    serial::write_str("apk: index ");
    serial::write_dec(PACKAGES as u64);
    serial::write_str(" packages, ");
    serial::write_dec((end - start) as u64);
    serial::write_str(" bytes\n");
    Ok(PACKAGES)
}

pub fn package_count() -> usize {
    unsafe { PACKAGES }
}

/// Writes up to `limit` matching "name version  description" lines into `out`.
pub unsafe fn search(term: &[u8], out: &mut [u8]) -> usize {
    let (start, end) = INDEX_RANGE;
    if end <= start {
        return 0;
    }
    let index = &core::slice::from_raw_parts((&raw const INDEX) as *const u8, INDEX_SIZE)[start..end];
    let mut written = 0usize;
    let mut offset = 0usize;
    while offset < index.len() {
        let rest = &index[offset..];
        let record_len = rest.windows(2).position(|w| w == b"\n\n").map_or(rest.len(), |p| p + 1);
        let record = &rest[..record_len];
        offset += record_len + 1;
        let name = field(record, b'P');
        if name.is_empty() || !contains(name, term) {
            continue;
        }
        let version = field(record, b'V');
        let description = field(record, b'T');
        let line_len = name.len() + 1 + version.len() + 2 + description.len().min(60) + 1;
        if written + line_len > out.len() {
            break;
        }
        for part in [name, b" ", version, b"  ", &description[..description.len().min(60)], b"\n"] {
            out[written..written + part.len()].copy_from_slice(part);
            written += part.len();
        }
    }
    written
}


