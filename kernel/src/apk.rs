//! Alpine package index support: gzip inflate, tar lookup and APKINDEX search.

use miniz_oxide::inflate::core::{decompress, inflate_flags, DecompressorOxide};
use miniz_oxide::inflate::TINFLStatus;

use crate::serial;

pub const BLOB_SIZE: usize = 64 * 1024 * 1024;
pub const INDEX_SIZE: usize = 8 * 1024 * 1024;

pub static mut BLOB_LEN: usize = 0;
const SCRATCH_SIZE: usize = 64 * 1024 * 1024;

// These used to be 140 MB of static arrays. They are leased from the frame allocator when a
// download, an index load or an install actually needs them and handed back afterwards.
static mut BLOB_LEASE: crate::memory::Lease = crate::memory::Lease::none();
static mut INDEX_LEASE: crate::memory::Lease = crate::memory::Lease::none();
static mut SCRATCH_LEASE: crate::memory::Lease = crate::memory::Lease::none();

/// The download buffer (empty if memory is exhausted).
pub unsafe fn blob() -> &'static mut [u8] {
    BLOB_LEASE.get(BLOB_SIZE).unwrap_or(&mut [])
}

unsafe fn index_buf() -> &'static mut [u8] {
    INDEX_LEASE.get(INDEX_SIZE).unwrap_or(&mut [])
}

unsafe fn scratch_buf() -> &'static mut [u8] {
    SCRATCH_LEASE.get(SCRATCH_SIZE).unwrap_or(&mut [])
}

/// Gives the download and extraction buffers back to the frame allocator.
pub unsafe fn release_temp() {
    BLOB_LEASE.release();
    SCRATCH_LEASE.release();
}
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
/// Byte offset inside INDEX where the community repository begins; records before it
/// come from main. Installation uses this to build the download path for the right repo.
static mut REPO_SPLIT: usize = 0;

/// Copies the lines install and search need (P, V, D, T, C, p plus blank record
/// separators) from `src` into INDEX at `at`, returning the number of bytes written.
unsafe fn compact(src: &[u8], at: usize) -> usize {
    let buffer = index_buf();
    if buffer.is_empty() {
        return 0;
    }
    let index = buffer.as_mut_ptr();
    let mut written = 0usize;
    for line in src.split(|b| b == &b'\n') {
        let keep = line.is_empty()
            || (line.len() >= 2 && line[1] == b':' && matches!(line[0], b'P' | b'V' | b'D' | b'T' | b'C' | b'p'));
        if !keep {
            continue;
        }
        if at + written + line.len() + 1 >= INDEX_SIZE {
            break;
        }
        core::ptr::copy_nonoverlapping(line.as_ptr(), index.add(at + written), line.len());
        written += line.len();
        *index.add(at + written) = b'\n';
        written += 1;
    }
    written
}

/// Downloads one repository index archive, inflates it into SCRATCH and compacts the
/// APKINDEX text into INDEX at `at`. Returns the compacted length.
unsafe fn load_repo(host: &str, path: &str, at: usize) -> Result<usize, &'static str> {
    let blob = blob();
    let (status, length) = crate::net::get(host, path, blob)?;
    if status != 200 {
        return Err("repository returned an error status");
    }
    let scratch = scratch_buf();
    let mut position = 0usize;
    loop {
        if position + 18 > length {
            return Err("no APKINDEX in archive");
        }
        let (used, written) = gunzip(&blob[position..length], scratch)?;
        if let Some((start, end)) = tar_find(&scratch[..written], "APKINDEX") {
            return Ok(compact(&scratch[start..end], at));
        }
        position += used;
    }
}

pub unsafe fn update(host: &str, path: &str) -> Result<usize, &'static str> {
    let result = update_inner(host, path);
    release_temp();
    result
}

unsafe fn update_inner(host: &str, _path: &str) -> Result<usize, &'static str> {
    REPO_SPLIT = 0;
    INDEX_RANGE = (0, 0);
    let main_len = load_repo(host, "/alpine/latest-stable/main/x86_64/APKINDEX.tar.gz", 0)?;
    REPO_SPLIT = main_len;
    let community_len = match load_repo(host, "/alpine/latest-stable/community/x86_64/APKINDEX.tar.gz", main_len) {
        Ok(length) => length,
        Err(reason) => {
            serial::write_str("apk: community index unavailable: ");
            serial::write_str(reason);
            serial::write_str("\n");
            0
        }
    };
    let total = main_len + community_len;
    INDEX_RANGE = (0, total);
    let index = index_buf();
    PACKAGES = index[..total].split(|b| b == &b'\n').filter(|l| l.starts_with(b"P:")).count();
    serial::write_str("apk: index ");
    serial::write_dec(PACKAGES as u64);
    serial::write_str(" packages, ");
    serial::write_dec(total as u64);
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
    let index = &index_buf()[start..end];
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
        let line_len = name.len() + 1 + version.len() + 2 + description.len().min(60) + 13;
        if written + line_len > out.len() {
            break;
        }
        for part in [name, b" ", version, b"  ", &description[..description.len().min(60)]] {
            out[written..written + part.len()].copy_from_slice(part);
            written += part.len();
        }
        if crate::fs::overlay_has_owner(core::str::from_utf8_unchecked(name)) {
            let marker = b" [installed]";
            out[written..written + marker.len()].copy_from_slice(marker);
            written += marker.len();
        }
        out[written] = b'\n';
        written += 1;
    }
    written
}



pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut block = [0u8; 64];
    let total = data.len();
    let mut offset = 0usize;
    let mut finished = false;
    let mut padded_one = false;
    while !finished {
        let remaining = total - offset;
        if remaining >= 64 {
            block.copy_from_slice(&data[offset..offset + 64]);
            offset += 64;
        } else {
            block = [0u8; 64];
            block[..remaining].copy_from_slice(&data[offset..]);
            offset = total;
            if !padded_one {
                block[remaining] = 0x80;
                padded_one = true;
            }
            if remaining < 56 {
                block[56..].copy_from_slice(&((total as u64) * 8).to_be_bytes());
                finished = true;
            }
        }
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for i in 0..5 {
        out[i * 4..i * 4 + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

fn base64_sha1(hash: &[u8; 20]) -> [u8; 28] {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = [b'='; 28];
    let mut o = 0;
    for chunk in hash.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        out[o] = TABLE[(n >> 18) as usize & 63];
        out[o + 1] = TABLE[(n >> 12) as usize & 63];
        if chunk.len() > 1 {
            out[o + 2] = TABLE[(n >> 6) as usize & 63];
        }
        if chunk.len() > 2 {
            out[o + 3] = TABLE[n as usize & 63];
        }
        o += 4;
    }
    out
}

fn octal(field: &[u8]) -> usize {
    field.iter().filter(|b| (b'0'..=b'7').contains(b)).fold(0usize, |n, b| n * 8 + (*b - b'0') as usize)
}

/// Extracts a data tar into the overlay under `owner`. Returns (files, bytes, skipped).
unsafe fn extract(tar: &[u8], owner: &str) -> Result<(usize, usize, usize), i64> {
    let (mut files, mut bytes, mut skipped) = (0usize, 0usize, 0usize);
    let mut offset = 0usize;
    while offset + 512 <= tar.len() && tar[offset] != 0 {
        let header = &tar[offset..offset + 512];
        let size = octal(&header[124..136]);
        let kind = header[156];
        let data_start = offset + 512;
        let data_end = (data_start + size).min(tar.len());
        offset = data_start + size.div_ceil(512) * 512;

        let mut raw = [0u8; 300];
        let mut length = 0usize;
        let prefix_end = header[345..500].iter().position(|b| *b == 0).unwrap_or(155);
        let name_end = header[..100].iter().position(|b| *b == 0).unwrap_or(100);
        if prefix_end > 0 {
            raw[..prefix_end].copy_from_slice(&header[345..345 + prefix_end]);
            raw[prefix_end] = b'/';
            length = prefix_end + 1;
        }
        raw[length..length + name_end].copy_from_slice(&header[..name_end]);
        length += name_end;
        let mut relative = &raw[..length];
        while relative.starts_with(b"./") || relative.starts_with(b"/") {
            relative = &relative[if relative[0] == b'.' { 2 } else { 1 }..];
        }
        let mut path = [0u8; 302];
        path[0] = b'/';
        path[1..1 + relative.len()].copy_from_slice(relative);
        let text = core::str::from_utf8(&path[..1 + relative.len()]).map_err(|_| -22i64)?;
        let text = text.trim_end_matches('/');
        let text = if text.is_empty() { "/" } else { text };        if text == "/" || text.contains("/../") || text.ends_with("/..") {
            continue;
        }
        match kind {
            b'0' | 0 => {
                crate::fs::overlay_mkdirs(text)?;
                crate::fs::overlay_add(text, owner, &tar[data_start..data_end], false)?;
                files += 1;
                bytes += size;
            }
            b'5' => {
                crate::fs::overlay_mkdirs(text)?;
                crate::fs::overlay_add(text, "", b"", true)?;
            }
            b'2' => {
                let target_end = header[157..257].iter().position(|b| *b == 0).unwrap_or(100);
                let target = &header[157..157 + target_end];
                if target.is_empty() {
                    skipped += 1;
                } else {
                    crate::fs::overlay_mkdirs(text)?;
                    crate::fs::overlay_add_link(text, owner, target)?;
                    skipped += 1;
                }
            }
            b'1' => {
                // Hardlink: the target is relative to the archive root, so copy its data.
                let target_end = header[157..257].iter().position(|b| *b == 0).unwrap_or(100);
                let target = &header[157..157 + target_end];
                let mut absolute = [0u8; 256];
                absolute[0] = b'/';
                let length = target.len().min(254);
                absolute[1..1 + length].copy_from_slice(&target[..length]);
                let resolved = core::str::from_utf8(&absolute[..1 + length]).ok().and_then(|path| crate::fs::file_data(path));
                match resolved {
                    Some(data) => {
                        crate::fs::overlay_mkdirs(text)?;
                        crate::fs::overlay_add(text, owner, data, false)?;
                        files += 1;
                        bytes += data.len();
                    }
                    None => skipped += 1,
                }
            }
            _ => skipped += 1,
        }
    }
    Ok((files, bytes, skipped))
}

unsafe fn index_slice() -> &'static [u8] {
    let (start, end) = INDEX_RANGE;
    if end <= start {
        return &[];
    }
    &index_buf()[start..end]
}

unsafe fn find_record<'a>(index: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    let mut offset = 0usize;
    while offset < index.len() {
        let rest = &index[offset..];
        let record_len = rest.windows(2).position(|w| w == b"\n\n").map_or(rest.len(), |p| p + 1);
        let record = &rest[..record_len];
        offset += record_len + 1;
        if field(record, b'P') == name {
            return Some(record);
        }
    }
    None
}

/// Finds the package that provides `token` (an index `p:` entry, optionally versioned).
unsafe fn find_provider<'a>(index: &'a [u8], token: &[u8]) -> Option<&'a [u8]> {
    let mut offset = 0usize;
    while offset < index.len() {
        let rest = &index[offset..];
        let record_len = rest.windows(2).position(|w| w == b"\n\n").map_or(rest.len(), |p| p + 1);
        let record = &rest[..record_len];
        offset += record_len + 1;
        for provide in field(record, b'p').split(|b| *b == b' ') {
            if provide.is_empty() {
                continue;
            }
            let base = provide.split(|b| *b == b'=').next().unwrap_or(provide);
            if base == token {
                return Some(record);
            }
        }
    }
    None
}

/// Installs `name` and every `so:` dependency the index says it needs.
pub unsafe fn install(name: &str) -> i64 {
    let code = install_inner(name);
    release_temp();
    code
}

unsafe fn install_inner(name: &str) -> i64 {
    let index = index_slice();
    if index.is_empty() {
        serial::write_str("apk: no index loaded; run pkg update\n");
        return -2;
    }
    let mut visiting = [false; 32];
    let code = install_tree(index, name, 0, &mut visiting);
    if code == 0 {
        crate::persist::snapshot();
    }
    code
}

unsafe fn install_tree(index: &[u8], name: &str, depth: usize, visiting: &mut [bool; 32]) -> i64 {
    if depth > 5 || crate::fs::overlay_has_owner(name) {
        return 0;
    }
    let record = match find_record(index, name.as_bytes()) {
        Some(record) => record,
        None => return -2,
    };
    if let Some(slot) = visiting.iter().position(|v| !*v) {
        visiting[slot] = true;
        for dependency in field(record, b'D').split(|b| *b == b' ') {
            if dependency.is_empty() || dependency[0] == b'!' || dependency.starts_with(b"cmd:") {
                continue;
            }
            if let Some(provider) = find_provider(index, dependency) {
                let provider_name = field(provider, b'P');
                if provider_name != name.as_bytes() {
                    if let Ok(provider_name) = core::str::from_utf8(provider_name) {
                        let code = install_tree(index, provider_name, depth + 1, visiting);
                        if code < 0 && code != -74 {
                            serial::write_str("apk: dependency ");
                            serial::write_str(provider_name);
                            serial::write_str(" failed, aborting\n");
                            visiting[slot] = false;
                            return code;
                        }
                    }
                }
            }
        }
        visiting[slot] = false;
    }
    let code = install_one(name, record);
    if code == 0 {
        // Alpine lists these only as recommendations, but a program that links OpenSSL cannot
        // verify any certificate without the CA bundle, and one that links ncurses cannot find
        // its terminal description without terminfo.
        let deps = field(record, b'D');
        for (token, extra) in [
            (&b"so:libssl.so.3"[..], "ca-certificates-bundle"),
            (&b"so:libcrypto.so.3"[..], "ca-certificates-bundle"),
            (&b"so:libncursesw.so.6"[..], "ncurses-terminfo-base"),
        ] {
            if contains(deps, token) && !crate::fs::overlay_has_owner(extra) {
                if let Some(extra_record) = find_record(index, extra.as_bytes()) {
                    let _ = install_one(extra, extra_record);
                }
            }
        }
    }
    code
}

/// Downloads, verifies and extracts one package record.
unsafe fn install_one(name: &str, record: &[u8]) -> i64 {
    let version = field(record, b'V');
    let checksum = field(record, b'C');
    let mut url = [0u8; 200];
    let mut length = 0usize;
    let base: &[u8] = if record.as_ptr() as usize - index_buf().as_ptr() as usize >= REPO_SPLIT {
        b"/alpine/latest-stable/community/x86_64/"
    } else {
        b"/alpine/latest-stable/main/x86_64/"
    };
    for part in [base, name.as_bytes(), b"-", version, b".apk"] {
        if length + part.len() > url.len() {
            return -36;
        }
        url[length..length + part.len()].copy_from_slice(part);
        length += part.len();
    }
    let path = core::str::from_utf8(&url[..length]).unwrap_or("/");
    let blob = blob();
    let (status, size) = match crate::net::get("dl-cdn.alpinelinux.org", path, blob) {
        Ok(result) => result,
        Err(reason) => {
            serial::write_str("apk: download failed: ");
            serial::write_str(reason);
            serial::write_str("\n");
            return -5;
        }
    };
    if status != 200 {
        serial::write_str("apk: mirror returned an error status\n");
        return -5;
    }
    if size == BLOB_SIZE {
        serial::write_str("apk: package exceeds the 64 MB download buffer, refusing a truncated install\n");
        return -27;
    }
    serial::write_str("apk: ");
    serial::write_str(name);
    serial::write_str(" ");
    serial::write_dec(size as u64);
    serial::write_str(" bytes\n");

    let scratch = scratch_buf();
    let mut position = 0usize;
    let mut verified = false;
    let mut installed = false;
    let _ = crate::fs::package_remove(name);
    while position + 18 <= size {
        let (used, written) = match gunzip(&blob[position..size], scratch) {
            Ok(result) => result,
            Err(reason) => {
                serial::write_str("apk: ");
                serial::write_str(reason);
                serial::write_str("\n");
                return -5;
            }
        };
        let tar = &scratch[..written];
        if tar_find(tar, ".PKGINFO").is_some() {
            let digest = sha1(&blob[position..position + used]);
            let expected = base64_sha1(&digest);
            if checksum.len() != 30 || &checksum[2..] != &expected[..] {
                serial::write_str("apk: checksum mismatch, refusing to install\n");
                return -74;
            }
            serial::write_str("apk: control sha1 verified\n");
            verified = true;
        } else if tar.first().map_or(false, |b| *b != 0) && !tar[..tar.len().min(1024)].windows(6).any(|w| w == b".SIGN.") {
            if !verified {
                serial::write_str("apk: data before verified control segment\n");
                return -74;
            }
            match extract(tar, name) {
                Ok((files, bytes, skipped)) => {
                    serial::write_str("apk: installed ");
                    serial::write_dec(files as u64);
                    serial::write_str(" files, ");
                    serial::write_dec(bytes as u64);
                    serial::write_str(" bytes, ");
                    serial::write_dec(skipped as u64);
                    serial::write_str(" links skipped\n");
                    installed = true;
                }
                Err(code) => {
                    let _ = crate::fs::package_remove(name);
                    return code;
                }
            }
        }
        position += used;
    }
    if installed { 0 } else { -22 }
}
/// Calls `visit(name, version, description)` for each package whose name contains `term`.
pub unsafe fn for_each_match(term: &[u8], mut visit: impl FnMut(&[u8], &[u8], &[u8])) {
    let index = index_slice();
    let mut offset = 0usize;
    while offset < index.len() {
        let rest = &index[offset..];
        let record_len = rest.windows(2).position(|w| w == b"\n\n").map_or(rest.len(), |p| p + 1);
        let record = &rest[..record_len];
        offset += record_len + 1;
        let name = field(record, b'P');
        if !name.is_empty() && contains(name, term) {
            visit(name, field(record, b'V'), field(record, b'T'));
        }
    }
}