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
