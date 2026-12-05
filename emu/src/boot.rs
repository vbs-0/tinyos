//! Direct boot of the TinyOS kernel under the Windows Hypervisor Platform.
//!
//! No firmware: the emulator loads the kernel's PE image into guest RAM, applies base
//! relocations, builds identity page tables and a GDT, enters 64-bit mode and calls
//! `efi_main` with a null system table and a pointer to a BootInfo block. Devices are a
//! 16550 serial port, a paravirtual doorbell (disk and host sockets) and an optional
//! framebuffer window. The local APIC is emulated by the hypervisor.

use std::collections::VecDeque;
use std::ffi::{c_void, OsStr};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use crate::shot;
use crate::window;

type Hresult = i32;
type Partition = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    fn GlobalLock(handle: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(handle: *mut c_void) -> i32;
}

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> *mut c_void;
    fn WinHttpConnect(session: *mut c_void, server: *const u16, port: u16, reserved: u32) -> *mut c_void;
    fn WinHttpOpenRequest(connect: *mut c_void, verb: *const u16, object: *const u16, version: *const u16, referrer: *const u16, types: *const *const u16, flags: u32) -> *mut c_void;
    fn WinHttpSendRequest(request: *mut c_void, headers: *const u16, headers_len: u32, optional: *const c_void, optional_len: u32, total: u64, context: usize) -> i32;
    fn WinHttpReceiveResponse(request: *mut c_void, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(request: *mut c_void, level: u32, name: *const u16, buffer: *mut c_void, length: *mut u32, index: *mut u32) -> i32;
    fn WinHttpReadData(request: *mut c_void, buffer: *mut c_void, wanted: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(handle: *mut c_void) -> i32;
}

/// Fetches an https URL on the host through WinHTTP so the guest gets plaintext
/// without implementing TLS. Returns (status, body length) or a negative error.
fn https_get(host: &str, path: &str, out: &mut [u8]) -> i64 {
    unsafe {
        let session = WinHttpOpen(wide("TinyOS/1.0").as_ptr(), 0, std::ptr::null(), std::ptr::null(), 0);
        if session.is_null() {
            return -5;
        }
        let connect = WinHttpConnect(session, wide(host).as_ptr(), 443, 0);
        if connect.is_null() {
            WinHttpCloseHandle(session);
            return -5;
        }
        let request = WinHttpOpenRequest(connect, wide("GET").as_ptr(), wide(path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0x0080_0000);
        if request.is_null() {
            WinHttpCloseHandle(connect);
            WinHttpCloseHandle(session);
            return -5;
        }
        let mut result = -5i64;
        if WinHttpSendRequest(request, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) != 0
            && WinHttpReceiveResponse(request, std::ptr::null_mut()) != 0
        {
            let mut status = [0u8; 8];
            let mut length = status.len() as u32;
            let mut index = 0u32;
            let mut code = 0u16;
            // WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER returns a DWORD.
            if WinHttpQueryHeaders(request, 19 | 0x2000_0000, std::ptr::null(), status.as_mut_ptr() as *mut c_void, &mut length, &mut index) != 0 {
                code = u32::from_le_bytes(status[..4].try_into().unwrap()) as u16;
            }
            let mut written = 0usize;
            loop {
                if written >= out.len() {
                    break;
                }
                let mut read = 0u32;
                let want = ((out.len() - written).min(1 << 20)) as u32;
                if WinHttpReadData(request, out[written..].as_mut_ptr() as *mut c_void, want, &mut read) == 0 || read == 0 {
                    break;
                }
                written += read as usize;
            }
            result = ((code as i64) << 32) | written as i64;
        }
        WinHttpCloseHandle(request);
        WinHttpCloseHandle(connect);
        WinHttpCloseHandle(session);
        result
    }
}

#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(hwnd: *mut c_void) -> i32;
    fn EmptyClipboard() -> i32;
    fn CloseClipboard() -> i32;
    fn SetClipboardData(format: u32, handle: *mut c_void) -> *mut c_void;
    fn GetClipboardData(format: u32) -> *mut c_void;
}

const CF_TEXT: u32 = 1;
const GMEM_MOVEABLE: u32 = 0x0002;

/// Copies the Windows clipboard into `out` (as CF_TEXT). Returns the byte count.
unsafe fn clipboard_read(out: &mut [u8]) -> usize {
    if OpenClipboard(std::ptr::null_mut()) == 0 {
        return 0;
    }
    let mut copied = 0;
    let handle = GetClipboardData(CF_TEXT);
    if !handle.is_null() {
        let text = GlobalLock(handle);
        if !text.is_null() {
            let bytes = std::ffi::CStr::from_ptr(text as *const i8).to_bytes();
            copied = bytes.len().min(out.len());
            out[..copied].copy_from_slice(&bytes[..copied]);
            GlobalUnlock(handle);
        }
    }
    CloseClipboard();
    copied
}

/// Replaces the Windows clipboard with the given text.
unsafe fn clipboard_write(data: &[u8]) -> bool {
    if OpenClipboard(std::ptr::null_mut()) == 0 {
        return false;
    }
    EmptyClipboard();
    let handle = GlobalAlloc(GMEM_MOVEABLE, data.len() + 1);
    if handle.is_null() {
        CloseClipboard();
        return false;
    }
    let target = GlobalLock(handle);
    if target.is_null() {
        CloseClipboard();
        return false;
    }
    std::ptr::copy_nonoverlapping(data.as_ptr(), target as *mut u8, data.len());
    *(target as *mut u8).add(data.len()) = 0;
    GlobalUnlock(handle);
    SetClipboardData(CF_TEXT, handle);
    CloseClipboard();
    true
}

/// Guest memory: 1536 MB, or `TINYOS_RAM_MB` (at least 192) on a computer with little free memory.
/// The allocation is committed but demand-zeroed, so untouched gigabytes cost no physical memory;
/// heavy JavaScript bundles genuinely need the headroom.
fn ram_bytes() -> usize {
    static BYTES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *BYTES.get_or_init(|| {
        let mb = std::env::var("TINYOS_RAM_MB").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1536);
        mb.clamp(192, 3072) << 20
    })
}
const FB_GPA: u64 = 0x8000_0000;
const FB_BYTES: usize = 4 << 20;
pub const FB_WIDTH: u32 = 1280;
pub const FB_HEIGHT: u32 = 800;
const LOAD_ADDRESS: u64 = 0x400_0000;
const BOOT_INFO: u64 = 0x7000;
const MEMORY_MAP: u64 = 0x6000;
const GDT: u64 = 0x8000;
const PML4: u64 = 0x10000;
const STACK_TOP: u64 = 0x9F000;

pub static QUIT: AtomicBool = AtomicBool::new(false);
pub static FB_POINTER: AtomicUsize = AtomicUsize::new(0);
pub static MOUSE_X: AtomicU32 = AtomicU32::new(640);
pub static MOUSE_Y: AtomicU32 = AtomicU32::new(400);
pub static MOUSE_BUTTONS: AtomicU32 = AtomicU32::new(0);
pub static MOUSE_WHEEL: AtomicI32 = AtomicI32::new(0);
pub static INPUT: Mutex<VecDeque<u8>> = Mutex::new(VecDeque::new());

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(std::iter::once(0)).collect()
}

struct Api {
    get_capability: unsafe extern "system" fn(u32, *mut c_void, u32, *mut u32) -> Hresult,
    create_partition: unsafe extern "system" fn(*mut Partition) -> Hresult,
    set_property: unsafe extern "system" fn(Partition, u32, *const c_void, u32) -> Hresult,
    setup_partition: unsafe extern "system" fn(Partition) -> Hresult,
    map_gpa: unsafe extern "system" fn(Partition, *const c_void, u64, u64, u32) -> Hresult,
    create_vp: unsafe extern "system" fn(Partition, u32, u32) -> Hresult,
    set_registers: unsafe extern "system" fn(Partition, u32, *const u32, u32, *const Reg) -> Hresult,
    get_registers: unsafe extern "system" fn(Partition, u32, *const u32, u32, *mut Reg) -> Hresult,
    run_vp: unsafe extern "system" fn(Partition, u32, *mut c_void, u32) -> Hresult,
    delete_vp: unsafe extern "system" fn(Partition, u32) -> Hresult,
    delete_partition: unsafe extern "system" fn(Partition) -> Hresult,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
struct Reg([u8; 16]);

impl Reg {
    fn u64(value: u64) -> Reg {
        let mut reg = Reg([0; 16]);
        reg.0[..8].copy_from_slice(&value.to_le_bytes());
        reg
    }
    fn segment(base: u64, limit: u32, selector: u16, attributes: u16) -> Reg {
        let mut reg = Reg([0; 16]);
        reg.0[0..8].copy_from_slice(&base.to_le_bytes());
        reg.0[8..12].copy_from_slice(&limit.to_le_bytes());
        reg.0[12..14].copy_from_slice(&selector.to_le_bytes());
        reg.0[14..16].copy_from_slice(&attributes.to_le_bytes());
        reg
    }
    fn table(base: u64, limit: u16) -> Reg {
        let mut reg = Reg([0; 16]);
        reg.0[6..8].copy_from_slice(&limit.to_le_bytes());
        reg.0[8..16].copy_from_slice(&base.to_le_bytes());
        reg
    }
    fn as_u64(&self) -> u64 {
        u64::from_le_bytes(self.0[..8].try_into().unwrap())
    }
}

unsafe fn symbol<T>(module: *mut c_void, name: &str) -> Result<T, String> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    let address = GetProcAddress(module, bytes.as_ptr());
    if address.is_null() {
        Err(format!("{name} missing"))
    } else {
        Ok(std::mem::transmute_copy(&address))
    }
}

unsafe fn load_api() -> Result<Api, String> {
    let module = LoadLibraryW(wide("WinHvPlatform.dll").as_ptr());
    if module.is_null() {
        return Err("WinHvPlatform.dll not found (enable Windows Hypervisor Platform)".into());
    }
    Ok(Api {
        get_capability: symbol(module, "WHvGetCapability")?,
        create_partition: symbol(module, "WHvCreatePartition")?,
        set_property: symbol(module, "WHvSetPartitionProperty")?,
        setup_partition: symbol(module, "WHvSetupPartition")?,
        map_gpa: symbol(module, "WHvMapGpaRange")?,
        create_vp: symbol(module, "WHvCreateVirtualProcessor")?,
        set_registers: symbol(module, "WHvSetVirtualProcessorRegisters")?,
        get_registers: symbol(module, "WHvGetVirtualProcessorRegisters")?,
        run_vp: symbol(module, "WHvRunVirtualProcessor")?,
        delete_vp: symbol(module, "WHvDeleteVirtualProcessor")?,
        delete_partition: symbol(module, "WHvDeletePartition")?,
    })
}

struct Image {
    entry: u64,
    end: u64,
}

fn rd16(data: &[u8], at: usize) -> usize {
    u16::from_le_bytes(data[at..at + 2].try_into().unwrap()) as usize
}
fn rd32(data: &[u8], at: usize) -> usize {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize
}
fn rd64(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}

/// Copies a PE32+ image into guest RAM at `base` and applies DIR64 relocations.
fn load_pe(pe: &[u8], ram: &mut [u8], base: u64) -> Result<Image, String> {
    if pe.len() < 0x40 || &pe[0..2] != b"MZ" {
        return Err("kernel is not a PE image".into());
    }
    let header = rd32(pe, 0x3C);
    if &pe[header..header + 4] != b"PE\0\0" {
        return Err("bad PE signature".into());
    }
    let sections = rd16(pe, header + 6);
    let optional_size = rd16(pe, header + 20);
    let optional = header + 24;
    if rd16(pe, optional) != 0x20B {
        return Err("kernel must be PE32+".into());
    }
    let entry_rva = rd32(pe, optional + 16) as u64;
    let image_base = rd64(pe, optional + 24);
    let image_size = rd32(pe, optional + 56);
    let headers_size = rd32(pe, optional + 60);
    let reloc_rva = rd32(pe, optional + 112 + 5 * 8);
    let reloc_size = rd32(pe, optional + 112 + 5 * 8 + 4);

    let at = base as usize;
    if at + image_size > ram.len() {
        return Err("kernel image does not fit in guest RAM".into());
    }
    ram[at..at + headers_size].copy_from_slice(&pe[..headers_size]);
    let table = optional + optional_size;
    for index in 0..sections {
        let section = table + index * 40;
        let virtual_size = rd32(pe, section + 8);
        let virtual_address = rd32(pe, section + 12);
        let raw_size = rd32(pe, section + 16);
        let raw_pointer = rd32(pe, section + 20);
        let copy = raw_size.min(virtual_size.max(raw_size));
        if raw_pointer + copy > pe.len() {
            return Err("truncated PE section".into());
        }
        ram[at + virtual_address..at + virtual_address + copy].copy_from_slice(&pe[raw_pointer..raw_pointer + copy]);
    }

    let delta = base.wrapping_sub(image_base);
    let mut offset = 0usize;
    let mut applied = 0usize;
    while reloc_rva != 0 && offset + 8 <= reloc_size {
        let page = u32::from_le_bytes(ram[at + reloc_rva + offset..at + reloc_rva + offset + 4].try_into().unwrap()) as usize;
        let block = u32::from_le_bytes(ram[at + reloc_rva + offset + 4..at + reloc_rva + offset + 8].try_into().unwrap()) as usize;
        if block < 8 {
            break;
        }
        for entry in 0..(block - 8) / 2 {
            let value = u16::from_le_bytes(ram[at + reloc_rva + offset + 8 + entry * 2..at + reloc_rva + offset + 10 + entry * 2].try_into().unwrap());
            if value >> 12 == 10 {
                let target = at + page + (value & 0xFFF) as usize;
                let old = u64::from_le_bytes(ram[target..target + 8].try_into().unwrap());
                ram[target..target + 8].copy_from_slice(&old.wrapping_add(delta).to_le_bytes());
                applied += 1;
            }
        }
        offset += block;
    }
    eprintln!("emu: kernel loaded at {base:#x}, {image_size} bytes, {applied} relocations");
    Ok(Image { entry: base + entry_rva, end: base + image_size as u64 })
}

fn put64(ram: &mut [u8], gpa: u64, value: u64) {
    ram[gpa as usize..gpa as usize + 8].copy_from_slice(&value.to_le_bytes());
}
fn put32(ram: &mut [u8], gpa: u64, value: u32) {
    ram[gpa as usize..gpa as usize + 4].copy_from_slice(&value.to_le_bytes());
}

fn build_guest_tables(ram: &mut [u8], image: &Image, apic_hz: u64) {
    // Identity map 4 GiB with 2 MiB pages: PML4 -> PDPT -> four PDs.
    put64(ram, PML4, (PML4 + 0x1000) | 3);
    for gib in 0..4u64 {
        put64(ram, PML4 + 0x1000 + gib * 8, (PML4 + 0x2000 + gib * 0x1000) | 3);
        for slot in 0..512u64 {
            let physical = gib * 0x4000_0000 + slot * 0x20_0000;
            put64(ram, PML4 + 0x2000 + gib * 0x1000 + slot * 8, physical | 0x83);
        }
    }
    // GDT: null, 64-bit code (0x08), data (0x10).
    put64(ram, GDT, 0);
    put64(ram, GDT + 8, 0x00AF_9B00_0000_FFFF);
    put64(ram, GDT + 16, 0x00CF_9300_0000_FFFF);

    // One conventional-memory descriptor: 1 MiB .. end of RAM (48-byte stride like UEFI).
    let descriptor = MEMORY_MAP as usize;
    ram[descriptor..descriptor + 48].fill(0);
    put32(ram, MEMORY_MAP, 7);
    put64(ram, MEMORY_MAP + 8, 0x10_0000);
    put64(ram, MEMORY_MAP + 24, (ram_bytes() as u64 - 0x10_0000) / 4096);

    ram[BOOT_INFO as usize..BOOT_INFO as usize + 96].fill(0);
    put64(ram, BOOT_INFO, u64::from_le_bytes(*b"TNYBOOT1"));
    put64(ram, BOOT_INFO + 8, FB_GPA);
    put32(ram, BOOT_INFO + 16, FB_WIDTH);
    put32(ram, BOOT_INFO + 20, FB_HEIGHT);
    put32(ram, BOOT_INFO + 24, FB_WIDTH);
    put32(ram, BOOT_INFO + 28, 1);
    put64(ram, BOOT_INFO + 32, MEMORY_MAP);
    put32(ram, BOOT_INFO + 40, 1);
    put32(ram, BOOT_INFO + 44, 48);
    put64(ram, BOOT_INFO + 48, LOAD_ADDRESS);
    put64(ram, BOOT_INFO + 56, image.end);
    put64(ram, BOOT_INFO + 64, apic_hz);
    put32(ram, BOOT_INFO + 72, 1);
}

struct Devices {
    ram: *mut u8,
    disk: Option<std::fs::File>,
    sockets: Vec<Option<TcpStream>>,
    jobs: Vec<Option<std::sync::Arc<crate::fetch::Job>>>,
    /// How much of each job's headers (0) and body (1) the guest has read so far.
    cursors: Vec<[usize; 2]>,
    websockets: Vec<Option<std::sync::Arc<crate::ws::Ws>>>,
    /// Per-websocket message being drained by the guest: (is_text, payload, bytes served).
    ws_pending: Vec<Option<(bool, Vec<u8>, usize)>>,
    poweroff: bool,
    out: std::io::Stdout,
}

impl Devices {
    fn serial_in(&mut self, port: u16) -> u32 {
        match port {
            0x3F8 => INPUT.lock().unwrap().pop_front().unwrap_or(0) as u32,
            0x3FD => 0x60 | (!INPUT.lock().unwrap().is_empty()) as u32,
            _ => 0,
        }
    }

    fn io_read(&mut self, port: u16) -> u32 {
        match port {
            0x3F8..=0x3FF => self.serial_in(port),
            _ => 0xFFFF_FFFF,
        }
    }

    fn io_write(&mut self, port: u16, value: u32) {
        match port {
            0x3F8 => {
                let mut handle = self.out.lock();
                let _ = handle.write_all(&[value as u8]);
                if value as u8 == b'\n' {
                    let _ = handle.flush();
                }
            }
            0x600 => self.doorbell(value as u64),
            _ => {}
        }
    }

    unsafe fn slice(&self, gpa: u64, len: usize) -> Option<&'static mut [u8]> {
        if gpa as usize + len > ram_bytes() {
            return None;
        }
        Some(std::slice::from_raw_parts_mut(self.ram.add(gpa as usize), len))
    }

    fn doorbell(&mut self, gpa: u64) {
        unsafe {
            let Some(call) = self.slice(gpa, 48) else { return };
            let op = u32::from_le_bytes(call[0..4].try_into().unwrap());
            let a = u64::from_le_bytes(call[16..24].try_into().unwrap());
            let b = u64::from_le_bytes(call[24..32].try_into().unwrap());
            let c = u64::from_le_bytes(call[32..40].try_into().unwrap());
            let result = self.execute(op, a, b, c);
            call[8..16].copy_from_slice(&result.to_le_bytes());
        }
    }

    unsafe fn execute(&mut self, op: u32, a: u64, b: u64, c: u64) -> i64 {
        match op {
            1 => {
                let Some(buffer) = self.slice(c, b as usize * 512) else { return -14 };
                let Some(file) = self.disk.as_mut() else { return -5 };
                use std::io::{Seek, SeekFrom};
                if file.seek(SeekFrom::Start(a * 512)).is_err() || file.read_exact(buffer).is_err() {
                    return -5;
                }
                0
            }
            41 => std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_secs() as i64)
                .unwrap_or(0),
            40 => {
                // HTTPS fetch through host TLS: a = guest "host NUL /path", b = out buffer, c = capacity.
                let Some(request) = self.slice(a, 2112) else { return -14 };
                let end = request.iter().position(|b| *b == 0).unwrap_or(request.len());
                let host = String::from_utf8_lossy(&request[..end]).to_string();
                let rest = &request[end.saturating_add(1)..];
                let rest_end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
                let path = String::from_utf8_lossy(&rest[..rest_end]).to_string();
                let Some(out) = self.slice(b, c as usize) else { return -14 };
                https_get(&host, &path, out)
            }
            4 => {
                let Some(name) = self.slice(a, b as usize) else { return -14 };
                let name = String::from_utf8_lossy(name).to_string();
                match (name.as_str(), 80u16).to_socket_addrs() {
                    Ok(addresses) => addresses
                        .filter_map(|address| match address {
                            SocketAddr::V4(v4) => Some(u32::from(*v4.ip()) as i64),
                            _ => None,
                        })
                        .next()
                        .unwrap_or(-2),
                    Err(_) => -2,
                }
            }
            5 => {
                let address = SocketAddr::new(Ipv4Addr::from(a as u32).into(), b as u16);
                match TcpStream::connect_timeout(&address, Duration::from_secs(10)) {
                    Ok(stream) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
                        let _ = stream.set_nodelay(true);
                        self.sockets.push(Some(stream));
                        self.sockets.len() as i64 - 1
                    }
                    Err(_) => -111,
                }
            }
            6 => {
                let Some(data) = self.slice(b, c as usize) else { return -14 };
                match self.sockets.get_mut(a as usize).and_then(|s| s.as_mut()) {
                    Some(stream) => match stream.write_all(data) {
                        Ok(()) => c as i64,
                        Err(_) => -32,
                    },
                    None => -9,
                }
            }
            7 => {
                let Some(buffer) = self.slice(b, c as usize) else { return -14 };
                match self.sockets.get_mut(a as usize).and_then(|s| s.as_mut()) {
                    Some(stream) => match stream.read(buffer) {
                        Ok(0) => -2,
                        Ok(count) => count as i64,
                        Err(error) if matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => 0,
                        Err(_) => -1,
                    },
                    None => -9,
                }
            }
            8 => {
                if let Some(slot) = self.sockets.get_mut(a as usize) {
                    *slot = None;
                }
                0
            }
            12 => {
                let wheel = MOUSE_WHEEL.swap(0, Ordering::SeqCst).clamp(-100, 100) as i8 as u8 as i64;
                (MOUSE_BUTTONS.load(Ordering::SeqCst) as i64 & 0xFF)
                    | (MOUSE_X.load(Ordering::SeqCst) as i64) << 8
                    | (MOUSE_Y.load(Ordering::SeqCst) as i64) << 24
                    | wheel << 40
            }
            13 => {
                let Some(buffer) = self.slice(c, b as usize * 512) else { return -14 };
                let Some(file) = self.disk.as_mut() else { return -5 };
                use std::io::{Seek, SeekFrom, Write};
                if file.seek(SeekFrom::Start(a * 512)).is_err() || file.write_all(buffer).is_err() {
                    return -5;
                }
                let _ = file.flush();
                0
            }
            11 => {
                self.poweroff = true;
                0
            }
            50 => {
                // Start an asynchronous HTTP(S) request: a = guest request blob, b = its length.
                let Some(blob) = self.slice(a, b as usize) else { return -14 };
                let Some(job) = crate::fetch::start(blob) else { return -22 };
                let slot = match self.jobs.iter().position(|j| j.is_none()) {
                    Some(slot) => slot,
                    None => {
                        self.jobs.push(None);
                        self.cursors.push([0; 2]);
                        self.jobs.len() - 1
                    }
                };
                self.jobs[slot] = Some(job);
                self.cursors[slot] = [0; 2];
                slot as i64
            }
            51 => {
                // Poll a request: -11 while it runs, -5 if the network failed, else status << 32 | body length.
                let Some(job) = self.jobs.get(a as usize).and_then(|j| j.clone()) else { return -9 };
                if !job.done.load(Ordering::SeqCst) {
                    return -11;
                }
                if job.failed.load(Ordering::SeqCst) {
                    return -5;
                }
                let reply = job.result.lock().unwrap();
                ((reply.status as i64) << 32) | reply.body.len() as i64
            }
            52 => {
                // Read the next bytes of a finished request: a = job | kind << 32 (0 headers, 1 body).
                let (index, kind) = ((a & 0xFFFF_FFFF) as usize, ((a >> 32) & 1) as usize);
                let Some(job) = self.jobs.get(index).and_then(|j| j.clone()) else { return -9 };
                let Some(out) = self.slice(b, c as usize) else { return -14 };
                let reply = job.result.lock().unwrap();
                let data = if kind == 0 { &reply.headers } else { &reply.body };
                let cursor = &mut self.cursors[index][kind];
                let count = out.len().min(data.len().saturating_sub(*cursor));
                out[..count].copy_from_slice(&data[*cursor..*cursor + count]);
                *cursor += count;
                count as i64
            }
            53 => {
                // Forget a request, cancelling it if it is still running.
                if let Some(job) = self.jobs.get_mut(a as usize).and_then(|slot| slot.take()) {
                    job.cancel.store(true, Ordering::SeqCst);
                }
                0
            }
            54 => {
                // Facts about a request: b = 0 bytes received, 1 content length (0 unknown), 2 header block length.
                let Some(job) = self.jobs.get(a as usize).and_then(|j| j.clone()) else { return -9 };
                match b {
                    0 => job.received.load(Ordering::SeqCst) as i64,
                    1 => job.total.load(Ordering::SeqCst) as i64,
                    2 => job.result.lock().unwrap().headers.len() as i64,
                    3 => job.result.lock().unwrap().status as i64,
                    4 => job.result.lock().unwrap().body.len() as i64,
                    _ => -22,
                }
            }
            55 => {
                // Open a websocket: blob is `url NUL protocols`. Returns a slot, negative on error.
                let Some(blob) = self.slice(a, b as usize) else { return -14 };
                let Some(ws) = crate::ws::start(blob) else { return -22 };
                let slot = match self.websockets.iter().position(|w| w.is_none()) {
                    Some(slot) => slot,
                    None => {
                        self.websockets.push(None);
                        self.ws_pending.push(None);
                        self.websockets.len() - 1
                    }
                };
                self.websockets[slot] = Some(ws);
                self.ws_pending[slot] = None;
                slot as i64
            }
            56 => {
                // Send a frame: a = slot | is_text << 32, b = payload, c = length.
                let (index, text) = ((a & 0xFFFF_FFFF) as usize, (a >> 32) & 1 == 1);
                let Some(ws) = self.websockets.get(index).and_then(|w| w.clone()) else { return -9 };
                let Some(payload) = self.slice(b, c as usize) else { return -14 };
                let payload = payload.to_vec();
                ws.send(&payload, text)
            }
            57 => {
                // Read into the oldest pending message: bits 0..31 bytes copied, 32 is_text,
                // 33 message finished, 34..35 connection state (0 connecting, 1 open, 2 closed,
                // 3 failed). Zero length means no message is waiting right now.
                let index = a as usize;
                let Some(ws) = self.websockets.get(index).and_then(|w| w.clone()) else { return -9 };
                let state = ws.state.load(Ordering::SeqCst) as i64;
                let Some(out) = self.slice(b, c as usize) else { return -14 };
                let out_len = out.len();
                let out_ptr = out.as_mut_ptr();
                let pending = self.ws_pending.get_mut(index).unwrap();
                if pending.is_none() {
                    if let Some((text, payload)) = ws.queue.lock().unwrap().pop_front() {
                        *pending = Some((text, payload, 0));
                    }
                }
                let (copied, text, fin) = match pending {
                    Some((text, payload, offset)) => {
                        let remain = payload.len() - *offset;
                        let count = remain.min(out_len);
                        unsafe { std::ptr::copy_nonoverlapping(payload.as_ptr().add(*offset), out_ptr, count) };
                        *offset += count;
                        let done = *offset >= payload.len();
                        (count, *text, done)
                    }
                    None => (0, false, false),
                };
                if fin {
                    *pending = None;
                }
                copied as i64 | (text as i64) << 32 | (fin as i64) << 33 | state << 34
            }
            58 => {
                // Close a websocket and drop the slot.
                if let Some(ws) = self.websockets.get_mut(a as usize).and_then(|slot| slot.take()) {
                    ws.close();
                }
                if let Some(p) = self.ws_pending.get_mut(a as usize) {
                    *p = None;
                }
                0
            }
            14 => {
                let Some(buffer) = self.slice(a, b as usize) else { return -14 };
                clipboard_read(buffer) as i64
            }
            15 => {
                let Some(data) = self.slice(a, b as usize) else { return -14 };
                if clipboard_write(data) { 0 } else { -1 }
            }
            _ => -38,
        }
    }
}

const REG_RAX: u32 = 0;
const REG_RCX: u32 = 1;
const REG_RDX: u32 = 2;
const REG_RSP: u32 = 4;
const REG_RIP: u32 = 0x10;
const REG_RFLAGS: u32 = 0x11;
const REG_ES: u32 = 0x12;
const REG_CS: u32 = 0x13;
const REG_SS: u32 = 0x14;
const REG_DS: u32 = 0x15;
const REG_FS: u32 = 0x16;
const REG_GS: u32 = 0x17;
const REG_LDTR: u32 = 0x18;
const REG_TR: u32 = 0x19;
const REG_IDTR: u32 = 0x1A;
const REG_GDTR: u32 = 0x1B;
const REG_CR0: u32 = 0x1C;
const REG_CR3: u32 = 0x1E;
const REG_CR4: u32 = 0x1F;
const REG_EFER: u32 = 0x2001;

pub struct Options {
    pub kernel: String,
    pub disk: Option<String>,
    pub headless: bool,
    pub shot: Option<(String, u64)>,
    pub inject: Option<String>,
}

pub fn run(options: Options) -> Result<(), String> {
    let pe = std::fs::read(&options.kernel).map_err(|e| format!("cannot read {}: {e}", options.kernel))?;
    let disk = match &options.disk {
        Some(path) => Some(std::fs::OpenOptions::new().read(true).write(true).open(path).map_err(|e| format!("cannot open {path}: {e}"))?),
        None => None,
    };

    let headless = options.headless;
    if let Some(script) = options.inject.clone() {
        std::thread::spawn(move || {
            let start = std::time::Instant::now();
            for step in script.split(';').filter(|s| !s.is_empty()) {
                let parts: Vec<u64> = step.split(':').filter_map(|p| p.parse().ok()).collect();
                if parts.len() < 4 {
                    continue;
                }
                let due = Duration::from_millis(parts[0]);
                if let Some(wait) = due.checked_sub(start.elapsed()) {
                    std::thread::sleep(wait);
                }
                MOUSE_X.store(parts[1] as u32, Ordering::SeqCst);
                MOUSE_Y.store(parts[2] as u32, Ordering::SeqCst);
                MOUSE_BUTTONS.store(parts[3] as u32, Ordering::SeqCst);
            }
        });
    }
    if let Some((path, seconds)) = options.shot.clone() {
        std::thread::spawn(move || {
            let snap = |out: &str| {
                let pointer = FB_POINTER.load(Ordering::SeqCst);
                if pointer != 0 {
                    let bytes = unsafe { std::slice::from_raw_parts(pointer as *const u8, (FB_WIDTH * FB_HEIGHT * 4) as usize) };
                    match shot::write_png(out, bytes, FB_WIDTH, FB_HEIGHT) {
                        Ok(()) => eprintln!("emu: framebuffer saved to {out}"),
                        Err(error) => eprintln!("emu: screenshot failed: {error}"),
                    }
                }
            };
            if path.contains("%d") {
                // A path with %d shoots every interval, numbered, until the vm stops: one boot
                // captures a memory or rendering curve instead of a single frame.
                let mut frame = 0u32;
                loop {
                    std::thread::sleep(Duration::from_secs(seconds.max(1)));
                    if QUIT.load(Ordering::SeqCst) {
                        break;
                    }
                    snap(&path.replace("%d", &frame.to_string()));
                    frame += 1;
                }
                return;
            }
            std::thread::sleep(Duration::from_secs(seconds));
            snap(&path);
            QUIT.store(true, Ordering::SeqCst);
        });
    }
    let worker = std::thread::spawn(move || run_vm(pe, disk));
    std::thread::spawn(|| {
        let mut byte = [0u8; 1];
        let mut stdin = std::io::stdin();
        while stdin.read(&mut byte).map(|n| n == 1).unwrap_or(false) {
            if byte[0] != b'\r' {
                INPUT.lock().unwrap().push_back(byte[0]);
            }
        }
    });
    if !headless {
        window::run();
        QUIT.store(true, Ordering::SeqCst);
    }
    worker.join().map_err(|_| "vm thread panicked".to_string())?
}

fn run_vm(pe: Vec<u8>, disk: Option<std::fs::File>) -> Result<(), String> {
    unsafe {
        let api = load_api()?;
        let mut present: u32 = 0;
        let mut written: u32 = 0;
        (api.get_capability)(0, &mut present as *mut u32 as *mut c_void, 4, &mut written);
        if present == 0 {
            return Err("no hypervisor present".into());
        }
        let mut apic_hz: u64 = 0;
        if (api.get_capability)(0x1005, &mut apic_hz as *mut u64 as *mut c_void, 8, &mut written) < 0 || apic_hz == 0 {
            apic_hz = 1_000_000_000;
        }
        eprintln!("emu: apic clock {apic_hz} Hz");

        let mut partition: Partition = std::ptr::null_mut();
        let status = (api.create_partition)(&mut partition);
        if status < 0 {
            return Err(format!("WHvCreatePartition failed (0x{status:08X})"));
        }
        let mut features: u64 = 0;
        if (api.get_capability)(0x1001, &mut features as *mut u64 as *mut c_void, 8, &mut written) >= 0 {
            let _ = (api.set_property)(partition, 0x1001, &features as *const u64 as *const c_void, 8);
        }
        let processors: u32 = 1;
        (api.set_property)(partition, 0x1FFF, &processors as *const u32 as *const c_void, 4);
        let apic_mode: u32 = 1; // xAPIC emulated by the hypervisor
        let status = (api.set_property)(partition, 0x1005, &apic_mode as *const u32 as *const c_void, 4);
        if status < 0 {
            return Err(format!("LocalApicEmulationMode failed (0x{status:08X})"));
        }
        if std::env::var("TINYOS_TRAP").is_ok() {
            let extended: u64 = 1 << 2; // ExceptionExit
            (api.set_property)(partition, 0x1, &extended as *const u64 as *const c_void, 8);
            let bitmap: u64 = (1 << 6) | (1 << 8) | (1 << 12) | (1 << 13) | (1 << 14);
            (api.set_property)(partition, 0x2, &bitmap as *const u64 as *const c_void, 8);
        }
        let status = (api.setup_partition)(partition);
        if status < 0 {
            return Err(format!("WHvSetupPartition failed (0x{status:08X})"));
        }

        let ram_layout = std::alloc::Layout::from_size_align(ram_bytes(), 4096).unwrap();
        let ram = std::alloc::alloc_zeroed(ram_layout);
        let fb_layout = std::alloc::Layout::from_size_align(FB_BYTES, 4096).unwrap();
        let fb = std::alloc::alloc_zeroed(fb_layout);
        if ram.is_null() || fb.is_null() {
            return Err("guest memory allocation failed".into());
        }
        FB_POINTER.store(fb as usize, Ordering::SeqCst);

        let guest = std::slice::from_raw_parts_mut(ram, ram_bytes());
        let image = load_pe(&pe, guest, LOAD_ADDRESS)?;
        build_guest_tables(guest, &image, apic_hz);

        let status = (api.map_gpa)(partition, ram as *const c_void, 0, ram_bytes() as u64, 7);
        if status < 0 {
            return Err(format!("map RAM failed (0x{status:08X})"));
        }
        let status = (api.map_gpa)(partition, fb as *const c_void, FB_GPA, FB_BYTES as u64, 7);
        if status < 0 {
            return Err(format!("map framebuffer failed (0x{status:08X})"));
        }
        let status = (api.create_vp)(partition, 0, 0);
        if status < 0 {
            return Err(format!("WHvCreateVirtualProcessor failed (0x{status:08X})"));
        }

        let names = [
            REG_RCX, REG_RDX, REG_RSP, REG_RIP, REG_RFLAGS, REG_CS, REG_DS, REG_ES, REG_SS, REG_FS, REG_GS,
            REG_LDTR, REG_TR, REG_IDTR, REG_GDTR, REG_CR0, REG_CR3, REG_CR4, REG_EFER,
        ];
        let values = [
            Reg::u64(BOOT_INFO),
            Reg::u64(0),
            Reg::u64(STACK_TOP - 8),
            Reg::u64(image.entry),
            Reg::u64(2),
            Reg::segment(0, 0xFFFF_FFFF, 0x08, 0x209B),
            Reg::segment(0, 0xFFFF_FFFF, 0x10, 0xC093),
            Reg::segment(0, 0xFFFF_FFFF, 0x10, 0xC093),
            Reg::segment(0, 0xFFFF_FFFF, 0x10, 0xC093),
            Reg::segment(0, 0xFFFF_FFFF, 0x10, 0xC093),
            Reg::segment(0, 0xFFFF_FFFF, 0x10, 0xC093),
            Reg::segment(0, 0xFFFF, 0, 0x82),
            Reg::segment(0, 0x67, 0, 0x8B),
            Reg::table(0, 0),
            Reg::table(GDT, 0x17),
            Reg::u64(0x8001_0033),
            Reg::u64(PML4),
            Reg::u64(0x620),
            Reg::u64(0xD01),
        ];
        let status = (api.set_registers)(partition, 0, names.as_ptr(), names.len() as u32, values.as_ptr());
        if status < 0 {
            return Err(format!("set registers failed (0x{status:08X})"));
        }
        // Return address for efi_main: zero.
        guest[(STACK_TOP - 8) as usize..STACK_TOP as usize].fill(0);

        let mut devices = Devices { ram, disk, sockets: Vec::new(), jobs: Vec::new(), cursors: Vec::new(), websockets: Vec::new(), ws_pending: Vec::new(), poweroff: false, out: std::io::stdout() };
        let mut exit = [0u8; 512];
        let mut result = Ok(());
        let mut halts = 0u32;
        loop {
            if QUIT.load(Ordering::SeqCst) || devices.poweroff {
                break;
            }
            let status = (api.run_vp)(partition, 0, exit.as_mut_ptr() as *mut c_void, exit.len() as u32);
            if status < 0 {
                result = Err(format!("run failed (0x{status:08X})"));
                break;
            }
            let reason = u32::from_le_bytes(exit[0..4].try_into().unwrap());
            match reason {
                2 => {
                    let access = u32::from_le_bytes(exit[68..72].try_into().unwrap());
                    let is_write = access & 1 != 0;
                    let size = ((access >> 1) & 7).max(1);
                    let port = u16::from_le_bytes(exit[72..74].try_into().unwrap());
                    let rax = u64::from_le_bytes(exit[80..88].try_into().unwrap());
                    let mut next_rax = rax;
                    if is_write {
                        devices.io_write(port, rax as u32);
                    } else {
                        let value = devices.io_read(port);
                        next_rax = match size {
                            1 => (rax & !0xFF) | (value as u64 & 0xFF),
                            2 => (rax & !0xFFFF) | (value as u64 & 0xFFFF),
                            _ => value as u64,
                        };
                    }
                    let length = (exit[10] & 0x0F) as u64;
                    let rip = u64::from_le_bytes(exit[32..40].try_into().unwrap()) + length.max(1);
                    let regs = [REG_RIP, REG_RAX];
                    let vals = [Reg::u64(rip), Reg::u64(next_rax)];
                    (api.set_registers)(partition, 0, regs.as_ptr(), if is_write { 1 } else { 2 }, vals.as_ptr());
                }
                8 => {
                    let rflags = u64::from_le_bytes(exit[40..48].try_into().unwrap());
                    if rflags & 0x200 == 0 {
                        result = Err("guest halted with interrupts disabled".into());
                        break;
                    }
                    halts += 1;
                    std::thread::sleep(Duration::from_millis(1));
                }
                0x1002 => {
                    let rip = u64::from_le_bytes(exit[32..40].try_into().unwrap());
                    let kind = exit[72];
                    let code = u32::from_le_bytes(exit[76..80].try_into().unwrap());
                    let bytes: Vec<String> = exit[52..52 + 8].iter().map(|b| format!("{b:02x}")).collect();
                    let names = [REG_RSP, 0x1B + 1, REG_CR3];
                    let mut regs = [Reg::default(); 3];
                    (api.get_registers)(partition, 0, names.as_ptr(), 1, regs.as_mut_ptr());
                    result = Err(format!("guest exception {kind} code={code:#x} at rip={rip:#x} rsp={:#x} bytes={}", regs[0].as_u64(), bytes.join(" ")));
                    break;
                }
                0x1002 => {
                    let rip = u64::from_le_bytes(exit[32..40].try_into().unwrap());
                    let kind = exit[72];
                    let code = u32::from_le_bytes(exit[76..80].try_into().unwrap());
                    let bytes: Vec<String> = exit[52..52 + 8].iter().map(|b| format!("{b:02x}")).collect();
                    let names = [REG_RSP, 0x1B + 1, REG_CR3];
                    let mut regs = [Reg::default(); 3];
                    (api.get_registers)(partition, 0, names.as_ptr(), 1, regs.as_mut_ptr());
                    result = Err(format!("guest exception {kind} code={code:#x} at rip={rip:#x} rsp={:#x} bytes={}", regs[0].as_u64(), bytes.join(" ")));
                    break;
                }
                other => {
                    let rip = u64::from_le_bytes(exit[32..40].try_into().unwrap());
                    if other == 1 {
                        let access = u32::from_le_bytes(exit[68..72].try_into().unwrap());
                        let gpa = u64::from_le_bytes(exit[72..80].try_into().unwrap());
                        let gva = u64::from_le_bytes(exit[80..88].try_into().unwrap());
                        eprintln!("emu: memory access fault type={} gpa={gpa:#x} gva={gva:#x}", access & 3);
                    }
                    let names = [REG_RAX, REG_RSP, REG_CR3];
                    let mut regs = [Reg::default(); 3];
                    (api.get_registers)(partition, 0, names.as_ptr(), 3, regs.as_mut_ptr());
                    result = Err(format!(
                        "unexpected exit 0x{other:X} at rip={rip:#x} rsp={:#x} (halts={halts})",
                        regs[1].as_u64()
                    ));
                    break;
                }
            }
        }
        let _ = std::io::stdout().flush();
        (api.delete_vp)(partition, 0);
        (api.delete_partition)(partition);
        QUIT.store(true, Ordering::SeqCst);
        result
    }
}
