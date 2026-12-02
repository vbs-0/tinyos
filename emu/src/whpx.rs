//! Windows Hypervisor Platform probe.
//!
//! Loads `WinHvPlatform.dll` dynamically so the emulator links with any host toolchain.
//! The probe checks that a hypervisor is present and that a partition can be created,
//! set up and deleted. Memory mapping and vCPU execution build on these calls.

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;

type Hresult = i32;
type Partition = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

type GetCapabilityFn = unsafe extern "system" fn(u32, *mut c_void, u32, *mut u32) -> Hresult;
type CreatePartitionFn = unsafe extern "system" fn(*mut Partition) -> Hresult;
type SetPartitionPropertyFn = unsafe extern "system" fn(Partition, u32, *const c_void, u32) -> Hresult;
type MapGpaRangeFn =
    unsafe extern "system" fn(Partition, *const c_void, u64, u64, u32) -> Hresult;
type CreateVirtualProcessorFn = unsafe extern "system" fn(Partition, u32, u32) -> Hresult;
type SetVirtualProcessorRegistersFn =
    unsafe extern "system" fn(Partition, u32, *const u32, u32, *const [u8; 16]) -> Hresult;
type GetVirtualProcessorRegistersFn =
    unsafe extern "system" fn(Partition, u32, *const u32, u32, *mut [u8; 16]) -> Hresult;
type RunVirtualProcessorFn =
    unsafe extern "system" fn(Partition, u32, *mut c_void, u32) -> Hresult;
type DeleteVirtualProcessorFn = unsafe extern "system" fn(Partition, u32) -> Hresult;
type SetupPartitionFn = unsafe extern "system" fn(Partition) -> Hresult;
type DeletePartitionFn = unsafe extern "system" fn(Partition) -> Hresult;

const WHV_CAPABILITY_CODE_HYPERVISOR_PRESENT: u32 = 0;
const WHV_PARTITION_PROPERTY_CODE_PROCESSOR_COUNT: u32 = 0x0000_1FFF;

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(std::iter::once(0)).collect()
}

unsafe fn symbol<T>(module: *mut c_void, name: &str) -> Option<T> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    let address = GetProcAddress(module, bytes.as_ptr());
    if address.is_null() {
        None
    } else {
        Some(std::mem::transmute_copy(&address))
    }
}

pub fn probe() -> Result<String, String> {
    unsafe {
        let module = LoadLibraryW(wide("WinHvPlatform.dll").as_ptr());
        if module.is_null() {
            return Err("WinHvPlatform.dll not found".to_string());
        }

        let get_capability: GetCapabilityFn =
            symbol(module, "WHvGetCapability").ok_or("WHvGetCapability missing")?;
        let create_partition: CreatePartitionFn =
            symbol(module, "WHvCreatePartition").ok_or("WHvCreatePartition missing")?;
        let set_property: SetPartitionPropertyFn =
            symbol(module, "WHvSetPartitionProperty").ok_or("WHvSetPartitionProperty missing")?;
        let setup_partition: SetupPartitionFn =
            symbol(module, "WHvSetupPartition").ok_or("WHvSetupPartition missing")?;
        let delete_partition: DeletePartitionFn =
            symbol(module, "WHvDeletePartition").ok_or("WHvDeletePartition missing")?;

        let mut present: u32 = 0;
        let mut written: u32 = 0;
        let status = get_capability(
            WHV_CAPABILITY_CODE_HYPERVISOR_PRESENT,
            &mut present as *mut u32 as *mut c_void,
            4,
            &mut written,
        );
        if status < 0 {
            return Err(format!("WHvGetCapability failed (0x{:08X})", status));
        }
        if present == 0 {
            return Err("no hypervisor present (enable Windows Hypervisor Platform)".to_string());
        }

        let mut partition: Partition = std::ptr::null_mut();
        let status = create_partition(&mut partition);
        if status < 0 {
            return Err(format!("WHvCreatePartition failed (0x{:08X})", status));
        }

        let processors: u32 = 1;
        let status = set_property(
            partition,
            WHV_PARTITION_PROPERTY_CODE_PROCESSOR_COUNT,
            &processors as *const u32 as *const c_void,
            4,
        );
        if status < 0 {
            delete_partition(partition);
            return Err(format!("WHvSetPartitionProperty failed (0x{:08X})", status));
        }

        let setup = setup_partition(partition);
        delete_partition(partition);
        if setup < 0 {
            return Err(format!("WHvSetupPartition failed (0x{:08X})", setup));
        }

        Ok("hypervisor present, partition created and set up".to_string())
    }
}

const WHV_X64_REGISTER_RAX: u32 = 0x00;
const WHV_X64_REGISTER_RSP: u32 = 0x04;
const WHV_X64_REGISTER_RIP: u32 = 0x10;
const WHV_X64_REGISTER_RFLAGS: u32 = 0x11;
const WHV_X64_REGISTER_ES: u32 = 0x12;
const WHV_X64_REGISTER_CS: u32 = 0x13;
const WHV_X64_REGISTER_SS: u32 = 0x14;
const WHV_X64_REGISTER_DS: u32 = 0x15;

const WHV_RUN_VP_EXIT_REASON_IO_PORT: u32 = 0x0000_0002;
const WHV_RUN_VP_EXIT_REASON_HALT: u32 = 0x0000_0008;

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct RegisterValue([u8; 16]);

fn segment_value(base: u64, limit: u32, selector: u16, attributes: u16) -> [u8; 16] {
    let mut value = [0u8; 16];
    value[0..8].copy_from_slice(&base.to_le_bytes());
    value[8..12].copy_from_slice(&limit.to_le_bytes());
    value[12..14].copy_from_slice(&selector.to_le_bytes());
    value[14..16].copy_from_slice(&attributes.to_le_bytes());
    value
}

/// Runs a tiny 16-bit guest that writes "HI\n" to COM1 and halts. Proves memory mapping,
/// vCPU creation, register setup, the run loop and port I/O exits.
pub fn run_test_guest() -> Result<String, String> {
    unsafe {
        let module = LoadLibraryW(wide("WinHvPlatform.dll").as_ptr());
        if module.is_null() {
            return Err("WinHvPlatform.dll not found".to_string());
        }
        let get_capability: GetCapabilityFn =
            symbol(module, "WHvGetCapability").ok_or("WHvGetCapability missing")?;
        let create_partition: CreatePartitionFn =
            symbol(module, "WHvCreatePartition").ok_or("WHvCreatePartition missing")?;
        let set_property: SetPartitionPropertyFn =
            symbol(module, "WHvSetPartitionProperty").ok_or("WHvSetPartitionProperty missing")?;
        let setup_partition: SetupPartitionFn =
            symbol(module, "WHvSetupPartition").ok_or("WHvSetupPartition missing")?;
        let map_gpa: MapGpaRangeFn =
            symbol(module, "WHvMapGpaRange").ok_or("WHvMapGpaRange missing")?;
        let create_vp: CreateVirtualProcessorFn =
            symbol(module, "WHvCreateVirtualProcessor").ok_or("WHvCreateVirtualProcessor missing")?;
        let set_registers: SetVirtualProcessorRegistersFn = symbol(
            module,
            "WHvSetVirtualProcessorRegisters",
        )
        .ok_or("WHvSetVirtualProcessorRegisters missing")?;
        let get_registers: GetVirtualProcessorRegistersFn = symbol(
            module,
            "WHvGetVirtualProcessorRegisters",
        )
        .ok_or("WHvGetVirtualProcessorRegisters missing")?;
        let run_vp: RunVirtualProcessorFn =
            symbol(module, "WHvRunVirtualProcessor").ok_or("WHvRunVirtualProcessor missing")?;
        let delete_vp: DeleteVirtualProcessorFn = symbol(module, "WHvDeleteVirtualProcessor")
            .ok_or("WHvDeleteVirtualProcessor missing")?;
        let delete_partition: DeletePartitionFn =
            symbol(module, "WHvDeletePartition").ok_or("WHvDeletePartition missing")?;

        let mut present: u32 = 0;
        let mut written: u32 = 0;
        get_capability(0, &mut present as *mut u32 as *mut c_void, 4, &mut written);
        if present == 0 {
            return Err("no hypervisor present".to_string());
        }

        let mut partition: Partition = std::ptr::null_mut();
        let status = create_partition(&mut partition);
        if status < 0 {
            return Err(format!("WHvCreatePartition failed (0x{status:08X})"));
        }

        let processors: u32 = 1;

        // WHPX expects the host processor features to be published before a vCPU exists.
        let mut features: u64 = 0;
        let mut features_written: u32 = 0;
        let capability = get_capability(
            0x0000_1001, // WHvCapabilityCodeProcessorFeatures
            &mut features as *mut u64 as *mut c_void,
            8,
            &mut features_written,
        );
        if capability >= 0 {
            let _ = set_property(
                partition,
                0x0000_1001, // WHvPartitionPropertyCodeProcessorFeatures
                &features as *const u64 as *const c_void,
                8,
            );
        }

        let status = set_property(
            partition,
            0x0000_1FFF,
            &processors as *const u32 as *const c_void,
            4,
        );
        if status < 0 {
            delete_partition(partition);
            return Err(format!("ProcessorCount failed (0x{status:08X})"));
        }
        let status = setup_partition(partition);
        if status < 0 {
            delete_partition(partition);
            return Err(format!("WHvSetupPartition failed (0x{status:08X})"));
        }

        // 1 MiB of page-aligned guest memory.
        let layout = std::alloc::Layout::from_size_align(1 << 20, 4096).unwrap();
        let memory = std::alloc::alloc_zeroed(layout);
        if memory.is_null() {
            delete_partition(partition);
            return Err("guest memory allocation failed".to_string());
        }

        // 16-bit guest at 0x1000: mov dx,0x3F8; mov al,'H'; out dx,al; ...; hlt
        let guest: [u8; 13] = [
            0xBA, 0xF8, 0x03, // mov dx, 0x3F8
            0xB0, b'H', 0xEE, // mov al,'H'; out dx,al
            0xB0, b'I', 0xEE, // mov al,'I'; out dx,al
            0xB0, 0x0A, 0xEE, // mov al,0x0A; out dx,al
            0xF4, // hlt
        ];
        std::ptr::copy_nonoverlapping(guest.as_ptr(), memory.add(0x1000), guest.len());

        let status = map_gpa(
            partition,
            memory as *const c_void,
            0,
            1 << 20,
            1 | 2 | 4, // read | write | execute
        );
        if status < 0 {
            delete_partition(partition);
            return Err(format!("WHvMapGpaRange failed (0x{status:08X})"));
        }

        let status = create_vp(partition, 0, 0);
        if status < 0 {
            delete_partition(partition);
            return Err(format!("WHvCreateVirtualProcessor failed (0x{status:08X})"));
        }

        let names = [
            WHV_X64_REGISTER_RAX,
            WHV_X64_REGISTER_RSP,
            WHV_X64_REGISTER_RIP,
            WHV_X64_REGISTER_RFLAGS,
            WHV_X64_REGISTER_CS,
            WHV_X64_REGISTER_DS,
            WHV_X64_REGISTER_ES,
            WHV_X64_REGISTER_SS,
        ];
        let mut values = [RegisterValue([0u8; 16]); 8];
        values[0].0[0..8].copy_from_slice(&0u64.to_le_bytes()); // rax
        values[1].0[0..8].copy_from_slice(&0x7000u64.to_le_bytes()); // rsp
        values[2].0[0..8].copy_from_slice(&0x1000u64.to_le_bytes()); // rip
        values[3].0[0..8].copy_from_slice(&2u64.to_le_bytes()); // rflags
        values[4].0 = segment_value(0, 0xFFFF, 0, 0x9B); // cs
        values[5].0 = segment_value(0, 0xFFFF, 0, 0x93); // ds
        values[6].0 = segment_value(0, 0xFFFF, 0, 0x93); // es
        values[7].0 = segment_value(0, 0xFFFF, 0, 0x93); // ss

        let status = set_registers(
            partition,
            0,
            names.as_ptr(),
            names.len() as u32,
            values.as_ptr() as *const [u8; 16],
        );
        if status < 0 {
            // Narrow down: try RIP alone and report both results.
            let single_names = [WHV_X64_REGISTER_RIP];
            let mut single_values = [RegisterValue([0u8; 16]); 1];
            single_values[0].0[0..8].copy_from_slice(&0x1000u64.to_le_bytes());
            let single = set_registers(
                partition,
                0,
                single_names.as_ptr(),
                1,
                single_values.as_ptr() as *const [u8; 16],
            );
            let mut read_values = [RegisterValue([0u8; 16]); 1];
            let read = get_registers(
                partition,
                0,
                single_names.as_ptr(),
                1,
                read_values.as_ptr() as *mut [u8; 16],
            );
            let value = u64::from_le_bytes(read_values[0].0[0..8].try_into().unwrap());
            delete_vp(partition, 0);
            delete_partition(partition);
            return Err(format!(
                "WHvSetVirtualProcessorRegisters failed (full 0x{status:08X}, rip-only 0x{single:08X}); read 0x{read:08X} rip=0x{value:X}"
            ));
        }

        let mut exit = [0u8; 256];
        let mut output = String::new();
        let mut steps = 0usize;
        loop {
            let status = run_vp(partition, 0, exit.as_mut_ptr() as *mut c_void, exit.len() as u32);
            if status < 0 {
                output.push_str(&format!("run failed (0x{status:08X})"));
                break;
            }
            let reason = u32::from_le_bytes(exit[0..4].try_into().unwrap());
            steps += 1;
            if reason == WHV_RUN_VP_EXIT_REASON_HALT {
                break;
            }
            if reason != WHV_RUN_VP_EXIT_REASON_IO_PORT {
                output.push_str(&format!("exit reason 0x{reason:08X}"));
                break;
            }

            // IoPortAccess union starts at offset 48.
            let access_info = u32::from_le_bytes(exit[68..72].try_into().unwrap());
            let is_write = access_info & 1 != 0;
            let access_size = 1u32 << ((access_info >> 1) & 0x7);
            let port = u16::from_le_bytes(exit[72..74].try_into().unwrap());
            let rax = u64::from_le_bytes(exit[80..88].try_into().unwrap());
            if is_write && port == 0x3F8 {
                let byte = (rax & 0xFF) as u8;
                output.push(byte as char);
                print!("{}", byte as char);
                use std::io::Write;
                let _ = std::io::stdout().flush();
            }

            // Advance RIP past the instruction.
            let instruction_length = (exit[10] & 0x0F) as u64;
            let rip = u64::from_le_bytes(exit[32..40].try_into().unwrap()) + instruction_length.max(1);
            let advance_names = [WHV_X64_REGISTER_RIP];
            let mut advance_values = [RegisterValue([0u8; 16]); 1];
            advance_values[0].0[0..8].copy_from_slice(&rip.to_le_bytes());
            set_registers(
                partition,
                0,
                advance_names.as_ptr(),
                1,
                advance_values.as_ptr() as *const [u8; 16],
            );

            if steps > 1000 {
                output.push_str("too many exits");
                break;
            }
            let _ = access_size;
        }

        delete_vp(partition, 0);
        delete_partition(partition);
        std::alloc::dealloc(memory, layout);

        Ok(output)
    }
}
