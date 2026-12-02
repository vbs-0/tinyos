use core::ffi::c_void;
use core::ptr;

use crate::serial;

pub type EfiStatus = usize;
pub type EfiHandle = *mut c_void;

const EFI_BUFFER_TOO_SMALL: usize = 0x8000_0000_0000_0005;
const EFI_LOADER_DATA: u32 = 2;

#[repr(C)]
pub struct TableHeader {
    pub signature: u64,
    pub revision: u32,
    pub header_size: u32,
    pub crc32: u32,
    pub reserved: u32,
}

#[repr(C)]
pub struct SystemTable {
    pub hdr: TableHeader,
    pub firmware_vendor: *mut u16,
    pub firmware_revision: u32,
    pub console_in_handle: EfiHandle,
    pub con_in: *mut c_void,
    pub console_out_handle: EfiHandle,
    pub con_out: *mut c_void,
    pub standard_error_handle: EfiHandle,
    pub std_err: *mut c_void,
    pub runtime_services: *mut c_void,
    pub boot_services: *mut BootServices,
    pub number_of_table_entries: usize,
    pub configuration_table: *mut c_void,
}

type GetMemoryMapFn = unsafe extern "efiapi" fn(
    *mut usize,
    *mut MemoryDescriptor,
    *mut usize,
    *mut usize,
    *mut u32,
) -> EfiStatus;

type AllocatePoolFn = unsafe extern "efiapi" fn(u32, usize, *mut *mut c_void) -> EfiStatus;
type FreePoolFn = unsafe extern "efiapi" fn(*mut c_void) -> EfiStatus;
type ExitBootServicesFn = unsafe extern "efiapi" fn(EfiHandle, usize) -> EfiStatus;
type HandleProtocolFn =
    unsafe extern "efiapi" fn(EfiHandle, *const Guid, *mut *mut c_void) -> EfiStatus;
type LocateProtocolFn =
    unsafe extern "efiapi" fn(*const Guid, *mut c_void, *mut *mut c_void) -> EfiStatus;

#[repr(C)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

const LOADED_IMAGE_GUID: Guid = Guid {
    data1: 0x5B1B31A1,
    data2: 0x9562,
    data3: 0x11D2,
    data4: [0x8E, 0x3F, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B],
};

#[repr(C)]
pub struct GraphicsOutputProtocol {
    pub query_mode: *mut c_void,
    pub set_mode: *mut c_void,
    pub blt: *mut c_void,
    pub mode: *mut GraphicsOutputMode,
}

#[repr(C)]
pub struct GraphicsOutputMode {
    pub max_mode: u32,
    pub mode: u32,
    pub info: *mut GraphicsOutputModeInfo,
    pub size_of_info: u64,
    pub frame_buffer_base: u64,
    pub frame_buffer_size: u64,
}

#[repr(C)]
pub struct GraphicsOutputModeInfo {
    pub version: u32,
    pub horizontal_resolution: u32,
    pub vertical_resolution: u32,
    pub pixel_format: u32,
    pub pixel_information: [u32; 4],
    pub pixels_per_scan_line: u32,
}

const GOP_GUID: Guid = Guid {
    data1: 0x9042_A9DE,
    data2: 0x23DC,
    data3: 0x4A38,
    data4: [0x96, 0xFB, 0x7A, 0xDE, 0xD0, 0x80, 0x51, 0x6A],
};

#[derive(Clone, Copy)]
pub struct GopInfo {
    pub base: u64,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: u32,
}

/// Captures the Graphics Output Protocol before boot services are exited.
pub unsafe fn gop(system_table: *mut SystemTable) -> Option<GopInfo> {
    if system_table.is_null() {
        return None;
    }
    let boot_services = (*system_table).boot_services;
    if boot_services.is_null() {
        return None;
    }
    let mut interface: *mut c_void = ptr::null_mut();
    let status = ((*boot_services).locate_protocol)(&GOP_GUID, ptr::null_mut(), &mut interface);
    if status != 0 || interface.is_null() {
        serial::write_str("gop: not found, status=");
        serial::write_hex(status as u64);
        serial::write_str("\n");
        return None;
    }
    let gop = interface as *const GraphicsOutputProtocol;
    let mode = (*gop).mode;
    if mode.is_null() {
        return None;
    }
    let info = (*mode).info;
    if info.is_null() {
        return None;
    }
    let captured = GopInfo {
        base: (*mode).frame_buffer_base,
        size: (*mode).frame_buffer_size,
        width: (*info).horizontal_resolution,
        height: (*info).vertical_resolution,
        stride: (*info).pixels_per_scan_line,
        format: (*info).pixel_format,
    };
    serial::write_str("gop: ");
    serial::write_dec(captured.width as u64);
    serial::write_str("x");
    serial::write_dec(captured.height as u64);
    serial::write_str(", stride=");
    serial::write_dec(captured.stride as u64);
    serial::write_str(", format=");
    serial::write_dec(captured.format as u64);
    serial::write_str("\n");
    Some(captured)
}

#[repr(C)]
pub struct LoadedImage {
    pub revision: u32,
    pub parent_handle: EfiHandle,
    pub system_table: *mut c_void,
    pub device_handle: EfiHandle,
    pub file_path: *mut c_void,
    pub reserved: *mut c_void,
    pub load_options_size: u32,
    pub load_options: *mut c_void,
    pub image_base: *mut c_void,
    pub image_size: u64,
}

/// Returns the loaded image's physical range through the LoadedImage protocol.
/// The frame allocator uses it to avoid handing out the kernel's own frames.
pub unsafe fn image_range(
    image_handle: EfiHandle,
    system_table: *mut SystemTable,
) -> (u64, u64) {
    if system_table.is_null() {
        return (0, 0);
    }
    let boot_services = (*system_table).boot_services;
    if boot_services.is_null() {
        return (0, 0);
    }
    let mut interface: *mut c_void = ptr::null_mut();
    let status = ((*boot_services).handle_protocol)(
        image_handle,
        &LOADED_IMAGE_GUID,
        &mut interface,
    );
    if status != 0 || interface.is_null() {
        serial::write_str("image: LoadedImage lookup failed ");
        serial::write_hex(status as u64);
        serial::write_str("\n");
        return (0, 0);
    }
    let loaded = interface as *const LoadedImage;
    let base = (*loaded).image_base as u64;
    let size = (*loaded).image_size;
    serial::write_str("image: ");
    serial::write_hex(base);
    serial::write_str(" + ");
    write_dec(size);
    serial::write_str(" bytes\n");
    (base, base + size)
}

#[repr(C)]
pub struct BootServices {
    pub hdr: TableHeader,
    pub raise_tpl: *mut c_void,
    pub restore_tpl: *mut c_void,
    pub allocate_pages: *mut c_void,
    pub free_pages: *mut c_void,
    pub get_memory_map: GetMemoryMapFn,
    pub allocate_pool: AllocatePoolFn,
    pub free_pool: FreePoolFn,
    pub create_event: *mut c_void,
    pub set_timer: *mut c_void,
    pub wait_for_event: *mut c_void,
    pub signal_event: *mut c_void,
    pub close_event: *mut c_void,
    pub check_event: *mut c_void,
    pub install_protocol_interface: *mut c_void,
    pub reinstall_protocol_interface: *mut c_void,
    pub uninstall_protocol_interface: *mut c_void,
    pub handle_protocol: HandleProtocolFn,
    pub reserved: *mut c_void,
    pub register_protocol_notify: *mut c_void,
    pub locate_handle: *mut c_void,
    pub locate_device_path: *mut c_void,
    pub install_configuration_table: *mut c_void,
    pub load_image: *mut c_void,
    pub start_image: *mut c_void,
    pub exit: *mut c_void,
    pub unload_image: *mut c_void,
    pub exit_boot_services: ExitBootServicesFn,
    pub get_next_monotonic_count: *mut c_void,
    pub stall: *mut c_void,
    pub set_watchdog_timer: *mut c_void,
    pub connect_controller: *mut c_void,
    pub disconnect_controller: *mut c_void,
    pub open_protocol: *mut c_void,
    pub close_protocol: *mut c_void,
    pub open_protocol_information: *mut c_void,
    pub protocols_per_handle: *mut c_void,
    pub locate_handle_buffer: *mut c_void,
    pub locate_protocol: LocateProtocolFn,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MemoryDescriptor {
    pub memory_type: u32,
    pub pad: u32,
    pub physical_start: u64,
    pub virtual_start: u64,
    pub number_of_pages: u64,
    pub attribute: u64,
}

pub struct MemoryMap {
    pub buffer: *const MemoryDescriptor,
    pub count: usize,
    pub descriptor_size: usize,
    pub map_key: usize,
}

/// Reads the UEFI memory map and reports it on the serial console.
/// This is the first M1 step: it proves boot services are reachable and
/// gives the frame allocator the data it needs in the next step.
pub unsafe fn report_memory(system_table: *mut SystemTable) -> Option<MemoryMap> {
    if system_table.is_null() {
        serial::write_str("memory: no system table\n");
        return None;
    }
    let boot_services = (*system_table).boot_services;
    if boot_services.is_null() {
        serial::write_str("memory: no boot services\n");
        return None;
    }
    let bs = &*boot_services;

    let mut size = 0usize;
    let mut map_key = 0usize;
    let mut descriptor_size = 0usize;
    let mut descriptor_version = 0u32;

    let first = (bs.get_memory_map)(
        &mut size,
        ptr::null_mut(),
        &mut map_key,
        &mut descriptor_size,
        &mut descriptor_version,
    );
    if first != EFI_BUFFER_TOO_SMALL {
        serial::write_str("memory: unexpected size probe status ");
        serial::write_hex(first as u64);
        serial::write_str("\n");
        return None;
    }

    let mut buffer: *mut c_void = ptr::null_mut();
    let mut attempts = 0;
    loop {
        let alloc_size = size + descriptor_size.saturating_mul(4);
        let allocated = (bs.allocate_pool)(EFI_LOADER_DATA, alloc_size, &mut buffer);
        if allocated != 0 || buffer.is_null() {
            serial::write_str("memory: allocate_pool failed ");
            serial::write_hex(allocated as u64);
            serial::write_str("\n");
            return None;
        }

        let status = (bs.get_memory_map)(
            &mut size,
            buffer as *mut MemoryDescriptor,
            &mut map_key,
            &mut descriptor_size,
            &mut descriptor_version,
        );
        if status == 0 {
            break;
        }

        (bs.free_pool)(buffer);
        buffer = ptr::null_mut();
        attempts += 1;
        if attempts >= 4 {
            serial::write_str("memory: get_memory_map failed ");
            serial::write_hex(status as u64);
            serial::write_str("\n");
            return None;
        }
    }

    let count = if descriptor_size == 0 { 0 } else { size / descriptor_size };
    let mut total_pages = 0u64;
    let mut index = 0usize;
    while index < count {
        let entry = (buffer as *const u8).add(index * descriptor_size) as *const MemoryDescriptor;
        total_pages += (*entry).number_of_pages;
        index += 1;
    }

    serial::write_str("memory map: ");
    write_dec(count as u64);
    serial::write_str(" entries, ");
    write_dec(total_pages * 4 / 1024);
    serial::write_str(" MiB\n");
    serial::write_str("map key: ");
    serial::write_hex(map_key as u64);
    serial::write_str(", descriptor size: ");
    write_dec(descriptor_size as u64);
    serial::write_str("\n");
    Some(MemoryMap {
        buffer: buffer as *const MemoryDescriptor,
        count,
        descriptor_size,
        map_key,
    })
}

/// Hands ownership of the machine to the kernel. After this call no UEFI boot
/// service may be used; serial port I/O keeps working.
pub unsafe fn exit_boot_services(
    system_table: *mut SystemTable,
    image_handle: EfiHandle,
    map_key: usize,
) -> bool {
    if system_table.is_null() {
        serial::write_str("ExitBootServices: no system table\n");
        return false;
    }
    let boot_services = (*system_table).boot_services;
    if boot_services.is_null() {
        serial::write_str("ExitBootServices: no boot services\n");
        return false;
    }
    let status = ((*boot_services).exit_boot_services)(image_handle, map_key);
    serial::write_str("ExitBootServices: ");
    serial::write_hex(status as u64);
    serial::write_str("\n");
    status == 0
}

pub fn write_dec(mut value: u64) {
    if value == 0 {
        serial::write_byte(b'0');
        return;
    }
    let mut buffer = [0u8; 20];
    let mut index = buffer.len();
    while value > 0 {
        index -= 1;
        buffer[index] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    for &byte in &buffer[index..] {
        serial::write_byte(byte);
    }
}


