?# Case Study ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â Building TinyOS from Scratch

This document records what was built, what broke, and how each failure was diagnosed. It is
updated at every milestone. The goal is a tiny x86_64 OS (own kernel, userland, package
client, GUI) plus a tiny emulator, with verified evidence for each step.

## Starting point

TinyOS v1 was a 12 MB image: a Linux 6.12 kernel plus an Alpine/BusyBox userland, launched
on Windows through QEMU. It worked, but it depended on a prebuilt distro userland and a
200 MB emulator. TinyOS keeps the useful properties (tiny image, Alpine package installs) and
removes the distro dependency.

## Decisions and why

| Decision | Reason |
|---|---|
| Rust `no_std` kernel, UEFI PE | No libc, no runtime; OVMF and real firmware load it directly |
| UEFI PE instead of multiboot2 | QEMU only loads ELF32 multiboot images; Rust x86_64 emits ELF64 |
| OVMF + ESP for QEMU | QEMU rejects a bare PE via `-kernel` unless it carries a bzImage header |
| Linux-compatible syscall subset | Stock static musl binaries must run; a custom libc was out of scope |
| `-M microvm` + virtio-mmio | One transport for QEMU and the own emulator; no PCI/MSI-X in M1 |
| Direct-boot protocol in `emu/` | A UEFI shim in three backends is not "tiny" |
| GNU host toolchain for `emu` | MSVC `link.exe` is not installed on this machine |

## Milestone log

### M0 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â first boot (2026-12-02)

Built `kernel.efi` as an `x86_64-unknown-uefi` binary exporting `efi_main`. It writes to
COM1 and halts. Size: **2048 bytes**.

Verified output under OVMF/QEMU:

```
BdsDxe: starting Boot0001 "UEFI QEMU HARDDISK QM00001"
TinyOS kernel (UEFI)
boot ok
```

Failures on the way:

1. **`qemu: invalid kernel header`** when booting the PE with `-kernel`. Cause: QEMU's
   `-kernel` path expects a bzImage or multiboot ELF, not an arbitrary PE. Fix: OVMF
   firmware plus a FAT ESP containing `EFI/BOOT/BOOTX64.EFI`.
2. **`link.exe not found`** when building the host emulator. Cause: the default
   `x86_64-pc-windows-msvc` toolchain has no MSVC linker installed. Fix: build host
   binaries with `+stable-x86_64-pc-windows-gnu`.
3. **2 KB image looked wrong.** Cause: assumption that a small kernel must be broken.
   Reality: PE headers plus a few hundred bytes of code; the size is legitimate.

### M1a ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â memory map (2026-12-02)

Added UEFI boot-services FFI: `GetMemoryMap`, `AllocatePool`, `FreePool`. First run failed
with `unexpected size probe status 0x8000000000000005`. Cause: EFI status codes set the
high error bit; `EFI_BUFFER_TOO_SMALL` is `0x8000_0000_0000_0005`, not `5`.

Second run failed with `get_memory_map failed 0x8000...0005`. Cause: allocating the pool
buffer itself grows the memory map by one descriptor, so the buffer is too small again.
Fix: retry loop that frees and reallocates with four descriptors of slack, up to four
attempts.

Verified output:

```
memory map: 98 entries, 12803 MiB
map key: 0x473, descriptor size: 48
```

### M1 task 1 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â ExitBootServices (2026-12-02)

Captured the map, then handed ownership to the kernel. Verified:

```
ExitBootServices: 0x0
boot services exited
```

After this point the kernel uses no firmware services; COM1 port I/O keeps working.

### M1 task 2 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â frame allocator (2026-12-02)

Added a bitmap allocator over the memory map: 4 GiB of 4 KiB frames, all used initially,
`EfiConventionalMemory` frames freed except the low 1 MiB and the loaded image range. The
image range comes from the LoadedImage protocol (`ImageBase`, `ImageSize`), not from a
guessed symbol address.

Verified output:

```
image: 0xde00000 + 155648 bytes
memory map: 99 entries, 12803 MiB
ExitBootServices: 0x0
boot services exited
frames free: 52656 (205 MiB)
self-test: allocated 1000 frames, distinct=yes, free before/alloc/free: 52656/51656/52656
```

The self-test proves three properties: allocation returns distinct frames, allocation
decrements the free counter exactly, and freeing restores it exactly.

### M1 task 3 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â page tables and W^X (2026-12-02)

Built PML4/PDPT/PD in `.bss`, identity-mapped 4 GiB with 2 MiB pages, set NX on every page
except the 2 MiB region containing the kernel image, enabled `EFER.NXE`, and loaded CR3.

Verified output:

```
paging: enabled, cr3=0xde23000, 4 GiB identity, NX default
self-test: allocated 1000 frames, distinct=yes, free before/alloc/free: 52650/51650/52650
```

The allocator self-test passing after the CR3 switch proves the new tables map the kernel,
its stack, the page tables themselves, and the pool memory used by the memory map.

Deferred: higher-half relocation. The UEFI target uses the small code model and is linked
at its load address, so a high-half alias needs a relink and a trampoline (M2).

### M1 task 4 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â IDT and exceptions (2026-12-02)

Built a 256-entry IDT with dedicated stubs for vectors 0-31 (error-code vectors handled
separately) and a default stub for the rest. `int3` prints and resumes; every other
exception prints and halts.

Verified output:

```
idt: loaded 256 vectors
exception 3 err=0 rip=0xddf8c4b
int3 returned
```

Failure on the way: the handler printed a garbage frame (vector 15253811232824, all-zero
dump). Disassembly showed `mov rdi, rcx` in the compiled handler: on the UEFI target,
`extern "C"` uses the Win64 ABI (first argument in `rcx`), while the assembly passes the
frame in `rdi`. Fix: declare the handler `extern "sysv64"`. This is the kind of ABI drift
that only shows up when assembly and Rust meet.

### M1 task 5 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â APIC timer (2026-12-02)

Enabled the local APIC through `IA32_APIC_BASE`, calibrated the timer against PIT channel 2
over a 50 ms window, and started it in periodic mode on vector 32 at 100 Hz.

Verified output:

```
apic: base=0xfee00000
apic: 62695120 ticks/s, initial=626951
timer: 100 Hz on vector 32
timer: 100 ticks
timer: 200 ticks
timer: 300 ticks
```

Failure on the way: every tick printed `exception 32` because the dispatcher wrote the
exception line before checking for the timer vector. Fix: handle vector 32 first, then
print for real exceptions. The tick counter then advanced silently at 100 Hz.

### M1 task 6 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â framebuffer ownership (2026-12-02)

Captured the Graphics Output Protocol before `ExitBootServices` (`1280x800, stride=1280,
format=1, base=0x80000000`, 3 MiB), then wrote pixels through the linear framebuffer after
the page-table switch. A color-bar test pattern was verified by capturing the QEMU window:
red, green, blue, yellow, magenta, cyan.

Text rendering needs a font asset, so the boot log stays on serial until the GUI milestone
provides the font. The framebuffer path itself is proven.

### M1 task 7 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â virtio-blk, M1 acceptance (2026-12-02)

QEMU q35 + OVMF has no virtio-mmio transport, so the block driver uses **legacy
virtio-pci** (`disable-modern=on`): a PCI scan finds vendor `0x1AF4` device `0x1001`,
BAR0 is an I/O BAR, and the legacy registers drive a queue in a page-aligned static
buffer. The disk is a 1 MiB raw image with `TINYOS` at offset 0.

Verified output:

```
virtio-blk: pci 2 bar0=0x6000
virtio-blk: queue ready, size=256 avail@4096 used@8192
virtio-blk: block 0: 0x54 0x49 0x4e 0x59 0x4f 0x53 0x0 ...
virtio-blk: ascii: TINYOS..........
```

Two failures on the way:

1. **Timeout with the wrong queue layout.** The first version laid out the queue for 8
   entries, but legacy virtio uses the device's queue size (256). Fix: compute
   `avail = 16 * size` and `used = align(avail + 6 + 2 * size, 4096)` from the reported
   size.
2. **Timeout with the right layout.** The avail ring index stayed 0, so the device saw no
   available buffer. Fix: write `ring[0] = head` first, then publish `idx = 1`.

Diagnostics that found it: `status=7`, `host_features=0x71006ed4`, `pfn_readback=0xddea`,
`used idx=0`, `avail.idx=0` ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â the last value exposed the bug.

## M2 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â userland

### M2 step 1 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â GDT and TSS (2026-12-02)

Built the kernel GDT (0x08 kernel code, 0x10 kernel data, 0x18 user data, 0x20 user code,
0x28 TSS) and a 104-byte TSS with RSP0 pointing at a 16 KiB static kernel stack. Loaded it
with `lgdt` plus a far return to reload CS, then `ltr`.

Verified:

```
gdt: loaded, tss rsp0=0xddee060
```

The full M1 boot still passes afterwards (int3, APIC timer, virtio block read, allocator
self-test), so the new selectors and the IDT rebuilt with CS=0x08 are consistent.

Failure on the way: `retfq` is not accepted by LLVM's assembler; `lretq` is the correct
mnemonic for a 64-bit far return.

### M2 step 2 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â ring 3 and syscalls (2026-12-02)

Configured SYSCALL/SYSRET MSRs (`EFER.SCE`, `STAR` with kernel CS 0x08 and user CS 0x23,
`LSTAR` = entry stub, `SFMASK` clears IF), added a `syscall` entry stub that switches to a
dedicated kernel stack and returns with `iretq`, and implemented three Linux-numbered
calls: `write` (1), `getpid` (39), `exit` (60).

Verified output:

```
ring3: entering user mode
hello from ring 3
ring3: exit syscall
```

Failure on the way: the first ring-3 entry died with page fault `err=0x15` (user
instruction fetch, protection violation). Cause: only the leaf PD entry had the user bit;
the PML4 and PDPT entries were still supervisor-only. x86 requires U/S=1 at every level.
Fix: set the user bit on PML4[0], the PDPT entry and the PD entry, then reload CR3.

Temporary scaffolding: the kernel image's 2 MiB region is marked user-accessible so the
test program can run. Per-process page tables replace this in the ELF-loader step.

### M2 step 3 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â ELF64 loader from disk (2026-12-02)

Disk layout: sector 0 holds `TINYOS2\0`, the ELF start sector and the ELF size; the ELF
starts at sector 1. The loader reads it over virtio-blk, maps every `PT_LOAD` page with
4 KiB user mappings (splitting the 2 MiB identity pages), maps a 16-page user stack, and
enters at `e_entry`.

Verified:

```
elf: 9312 bytes from sector 1
elf: entering user program at 0x400000
user elf: hello from 0x400000
ring3: exit syscall
```

Failures on the way, in order:

1. **Sector field always zero.** Stores to a static request header were elided because
   nothing in Rust reads that memory; the device does, via DMA. Fix: stack buffers whose
   addresses escape into volatile descriptors.
2. **Stale used-ring index.** Resetting the queue did not clear ring memory, so an old
   used index faked completion and returned the previous sector. Fix: zero both rings on
   init and keep one queue across requests.
3. **Wrong ELF sector.** The disk header said sector 8 while the builder wrote the ELF at
   sector 1. Fix: header now says 1.
4. **`ET_DYN` rejected.** Rust emits PIE by default. Fix: accept `e_type` 2 and 3.
5. **Overlapping segments.** `PT_LOAD` at `0x400000` (R+X) and `0x400028` (R) share a page;
   the second mapping set NX and overwrote the first. Fix: reuse the existing frame and
   merge permissions (executable/writable union).
6. **#GP from a non-canonical address.** Masking a huge-page base with `!0x1F_FFFF` kept
   the NX bit (bit 63), producing `0x8000...`. Fix: mask `0x000F_FFFF_FFE0_0000`.

### M2 step 4 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â interactive user shell (2026-12-02)

Added serial input (`read` syscall 0, blocking with echo), and replaced the test program
with a shell loop: prompt, line input, `help`, `exit`, and an echo command.

Verified over a TCP serial chardev:

```
tinyos> help
[help] commands: help, exit
tinyos> hello world
[cmd:hello world]
tinyos> exit
[bye]
```

Failure on the way: the shell's output was mangled (`[cmd:[cmd]`) even though literal
writes worked. Cause: the kernel's Rust syscall dispatcher clobbers caller-saved registers
(`rdi`, `rsi`, `rdx`, `r8`-`r10`), but the Linux syscall ABI requires all registers except
`rax`, `rcx` and `r11` to survive. The user compiler kept the buffer pointer in `rsi`
across the first write, so the next write used a garbage pointer. Fix: the entry stub now
saves and restores every register around `syscall_dispatch`.

### M2 step 5 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â ramfs and shell applets (2026-12-02)

Added a read-only ramfs (`/`, `/README`, `/etc/motd`, `/bin`) with an fd table, plus
syscalls `openat` (257), `close` (3), `getdents64` (217) and `getprocs` (500). The shell
gained `ls`, `cat <file>` and `ps`.

Verified:

```
tinyos> ls
README
etc
bin
tinyos> cat /README
TinyOS ramfs
Every file here is read-only for now.
tinyos> ps
  PID  STATE  NAME
    1  run    sh
```

Failure on the way: `ps` jumped to RIP 0. Cause: the user ELF was `ET_DYN` (PIE) with
`R_X86_64_RELATIVE` relocations, and the loader does not apply relocations. Fix: build the
user program with `-C relocation-model=static -C link-arg=-no-pie`; it is now `ET_EXEC`
with zero relocation sections.

## M3 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â packages

### M3 step 1 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â local repo and install/remove (2026-12-02)

Added a writable overlay over the read-only ramfs and a local package repo (`hello`,
`motd2`). `pkg install` copies a package's file into the overlay; `pkg remove` deletes it;
`pkg list` marks installed packages. Syscalls 501/502/503 back the applet.

Verified:

```
tinyos> pkg list
hello
motd2
tinyos> pkg install hello
[pkg] installed
tinyos> ls /bin
hello
tinyos> cat /bin/hello
#!/bin/sh
echo hello from a TinyOS package
tinyos> pkg list
hello [installed]
motd2
tinyos> pkg remove hello
[pkg] removed
tinyos> ls /bin
```

The overlay is the same copy-up model the real package client uses; only the transport is
local. A network mirror (virtio-net + smoltcp) replaces the local repo next.

## M4 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â GUI

### M4 step 1 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â framebuffer desktop (2026-12-02)

Added a 5x7 bitmap font and a display-only desktop: top bar, file manager, task manager,
resource monitor (live free memory) and network panel, plus a console strip that mirrors
user `write` output. Screenshot: `docs/evidence/gui.png`.

Input devices and per-app windows are the next GUI step; the shell remains driven over
serial until then.

### M4 step 2 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â PS/2 keyboard (2026-12-02)

Added an i8042 scancode-set-1 driver (ring buffer, IDT vector 33 stub, PIC IRQ1 unmask)
and wired it into `read(0)` ahead of serial input.

Finding: unmasking IRQ1 produces a `#DB` (vector 1) immediately after `sti` at boot, before
any key is pressed. The driver code is committed, but the unmask is disabled, so boot and
the shell stay stable. Next: inspect the PIC initialization state and the vector-33 IDT
entry, or move to a virtio-input device, which avoids the legacy PIC entirely.

Follow-up: the `#DB` was IRQ1 arriving on vector 1 because firmware left the PIC unmapped.
Remapping the PIC to 0x20/0x28 fixes the boot fault, but IRQ1 still delivers no keys, both
through the PIC and through an IOAPIC GSI1 redirection entry (0xFEC00000, vector 0x21).
Enabling the i8042 interface (command 0xAE) and draining the output buffer changed nothing.
The init call remains disabled; virtio-input is the more reliable path.

## M6 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â image

### M6 step 1 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â release packaging (2026-12-02)

`make image` builds the kernel and user ELF, packs `kernel.efi`, `disk.img`, a one-click
`run.ps1` and the README into `release/tinyos.zip` (about 20 KB).

## M5 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â emulator

### M5 step 1 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â WHPX partition (2026-12-02)

`emu --whpx` loads `WinHvPlatform.dll` dynamically (no import library needed), confirms a
hypervisor is present, creates a partition, sets the processor count and calls
`WHvSetupPartition`, then deletes the partition.

Verified:

```
whpx: hypervisor present, partition created and set up
```

Failures on the way:

1. **`WHvSetupPartition` failed `0x80370304`** with no properties set. The partition needs
   a processor count first.
2. **`WHvSetPartitionProperty` failed `0x80070032`** (not supported) with property code
   `0x0C`. Probing codes 1-16 showed only `0x03`/`0x04` accepted; the real value is not in
   that range.
3. Microsoft's enumeration documents `WHvPartitionPropertyCodeProcessorCount = 0x00001FFF`.
   With that code and a `UINT32` value of 1, setup succeeds.

Next: `WHvMapGpaRange` for guest memory, `WHvCreateVirtualProcessor`, register setup, the
run loop, and an exit handler for port I/O (serial).

### M5 step 2 ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â memory, vCPU and run loop (2026-12-02)

Implemented: 1 MiB page-aligned guest memory, `WHvMapGpaRange` with read/write/execute,
`WHvCreateVirtualProcessor`, a 16-bit test guest that writes `HI\n` to port `0x3F8` and
halts, the `WHvRunVirtualProcessor` loop, and `IoPortAccess` exit handling (access info at
offset 68, port at 72, RAX at 80, RIP advance from the instruction length at exit[10]).

Blocked: `WHvSetVirtualProcessorRegisters` returns `0x80070057` (E_INVALIDARG) for the
8-register set and for a single RIP write. The signature, the 16-byte aligned
`WHV_REGISTER_VALUE` array and the register names (RIP `0x10`, RFLAGS `0x11`, CS `0x13`)
match `WinHvPlatformDefs.h`. Next: compare against the Microsoft `windows` crate bindings or
the SDK header, and check whether `ProcessorFeatures` must be set before register access.

Resolved: the documented signature is
`WHvSetVirtualProcessorRegisters(Partition, VpIndex, RegisterNames, RegisterCount, RegisterValues)`
ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â count **before** values. The implementation had count and values swapped, so both get and
set returned E_INVALIDARG. With the order fixed:

```
HI
emu: guest output: "HI\n"
```

That is a real 16-bit guest executing under WHPX: memory mapped, vCPU created, registers
set, port-0x3F8 writes trapped and printed, then `hlt` exits cleanly.

## Verification commands

```
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
cargo build -p kernel --release --target x86_64-unknown-uefi
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/run-ovmf.ps1

cargo +stable-x86_64-pc-windows-gnu build -p emu --release
cargo +stable-x86_64-pc-windows-gnu run -p emu --release -- --check <kernel.efi>
```

## Current risks

* The frame allocator covers 4 GiB; machines with more RAM need a larger bitmap.
* `EfiBootServicesCode`/`Data` frames are not reclaimed yet; 205 MiB free of 256 MiB is
  expected with OVMF.
* No page tables yet, so the allocator hands out identity-mapped physical addresses.
* The emulator is still a classifier; WHPX work starts at M5.

## Next

Task 3: higher-half page tables with W^X, then IDT/timer, console abstraction, virtio-mmio
and virtio-blk block 0 read.


## Keyboard: PS/2 dead end, virtio-input works

The PS/2 path never delivered a key. Remapping the PIC to 0x20/0x28 removed a boot `#DB`,
and the i8042 interface was enabled with IRQ1 unmasked, then via an IOAPIC GSI1 entry,
then with IRQ1 enabled in the controller command byte. No scancodes arrived through any
route, so the driver stayed disabled.

virtio-input replaced it. The first attempt used the legacy virtio-pci layout (I/O BAR,
PFN queue). QEMU exposes `virtio-keyboard-pci` as **modern-only** (`0x1AF4:0x1052`) and
ignores `disable-modern=on`, so the device has no I/O BAR and the legacy driver could not
bind. A PCI dump confirmed the device and its BARs:

```
pci 3: 0x1af4:0x1052
BAR4: 64 bit prefetchable memory at 0xc000000000 [0xc000003fff]
```

Two bugs surfaced after switching to modern virtio-pci. `bar_address` rejected the device
because a 64-bit BAR stores only flag bits in the low dword, so the zero check ran before
the high dword was folded in. And `map_page` was hardcoded to the 4 GiB identity map
(`PML4[0]`, `PD[gib]`), so mapping `0xC000000000` indexed out of bounds and panicked.
The fix was a generic four-level walk (`map_high`) that allocates PML4/PDPT/PD/PT levels
on demand, plus correct 64-bit BAR assembly.

With the BAR mapped, the event queue delivers 8-byte events. `sendkey l`, `sendkey s`,
`sendkey ret` through the QEMU monitor now runs `ls` in the shell:

```
virtio-input: modern ready
tinyos> ls
README
etc
bin
```

The keyboard is wired into `run-disk`, `make-image`, the release runner and the smoke test.

## virtio-net: first packets

`kernel/src/virtio_net.rs` is a modern virtio-pci driver with rx queue 0 and tx queue 1,
polled. It negotiates VIRTIO_F_VERSION_1 and the MAC feature, reads the MAC from the device
config capability, and posts 16 receive buffers. The 12-byte `virtio_net_hdr` precedes each
frame. The proof is a hand-built DHCP discover (Ethernet + IPv4 + UDP + BOOTP, IP header
checksum computed in the kernel) against QEMU user-mode networking:

```
virtio-net: ready mac=0x52:0x54:0x0:0x12:0x34:0x56
net: dhcp discover sent
net: dhcp offer yiaddr=10.0.2.15
```

Both checks are in `make test`. The run scripts now attach `virtio-net-pci` on a user-mode
netdev.

## smoltcp: DHCP, DNS, TCP and HTTP from the kernel

The hand-built DHCP frame proved the NIC; the real stack is smoltcp 0.14.0 (no_std, no
heap, 0BSD, published months ago, not yanked) with only `medium-ethernet`, `proto-ipv4`,
`socket-tcp/udp/dhcpv4/dns`. `kernel/src/net.rs` implements smoltcp's `Device` over the
virtio-net queues and runs one poll loop: DHCP lease, DNS A query, TCP connect to port 80,
`GET` and the status line. Time comes from `rdtsc` (assumed 2 GHz; only used for protocol
timers). Result against QEMU user networking and the real Alpine CDN:

```
net: dhcp configured 10.0.2.15
net: dns dl-cdn.alpinelinux.org = 151.101.66.132
net: http HTTP/1.1 200 OK
```

Build note: smoltcp pulls crates with build scripts, which compile for the host. The MSVC
host has no `link.exe`, so the kernel now builds with the GNU toolchain
(`cargo +stable-x86_64-pc-windows-gnu build -p kernel --target x86_64-unknown-uefi`),
the same one used for the emulator. Makefile and scripts were updated; the smoke test adds
DHCP, DNS and internet HTTP checks.

## fetch: network from the shell

The stack became persistent (`net::init()` at boot leases DHCP; `net::get()` resolves, connects
and returns the body). Syscall 504 takes `host/path`, downloads into a 2 MiB kernel blob and
returns `status << 32 | length`; syscall 505 copies the blob out in chunks. The shell command
`fetch` prints status, size and a printable preview:

```
tinyos> fetch dl-cdn.alpinelinux.org/alpine/latest-stable/main/x86_64/APKINDEX.tar.gz
HTTP 200, 528796 bytes
tinyos> fetch example.invalid/x
net: dns failed
fetch: failed (is the network up?)
```

`scripts/shell-test.ps1` runs QEMU with a socket chardev (`logfile=` records output), waits for
each prompt and types commands, so the smoke test now drives `ls`, `cat`, `ps`, `pkg`, and
`fetch` against the real internet. An early run split commands because `powershell -File`
flattens string arrays; the script is invoked in-process instead.

## pkg update / pkg search against the real Alpine index

`kernel/src/apk.rs` adds gzip (miniz_oxide 0.9.1, `default-features = false`, core API only, no heap),
a tar walker, and APKINDEX record parsing. The first attempt inflated one gzip member and found no
`APKINDEX`: the Alpine file is **two concatenated gzip members** (a signature tar, then the index tar),
so `update()` loops over members until `tar_find` locates `APKINDEX`. Result:

```
tinyos> pkg update
apk: index 5964 packages, 2371872 bytes
tinyos> pkg search busybox
busybox 1.37.0-r32  Size optimized toolbox of many common UNIX utilities
busybox-static 1.37.0-r32  Statically linked Busybox
```

The index lives in an 8 MiB static buffer; the 2 MiB download blob is shared with `fetch`.

## pkg install from Alpine: download, verify, extract

The overlay grew from 8 static entries to 512 entries backed by a 16 MiB arena, with directories
and per-entry owners so `pkg remove` deletes exactly what a package added (implicit parent
directories have no owner and survive). `apk::install` finds the record in the index, downloads
`<name>-<version>.apk`, then walks the concatenated gzip members: signature, control, data.

Two surprises. The signature member starts with a PAX header (`./PaxHeaders/.SIGN.RSA.<key>`),
not the signature file, so classifying by the first filename misfiled it as data and the
install was refused ("data before verified control segment"); it now searches the first headers
for `.SIGN.`. The index checksum `C:Q1<base64>` is the SHA-1 of the raw control gzip member, so the
kernel carries a small SHA-1 and base64 encoder; a mismatch refuses the install. The data tar is
only extracted after the control segment verified.

```
tinyos> pkg install busybox-static
apk: downloaded 641479 bytes
apk: control sha1 verified
apk: installed 1 files, 1038696 bytes, 2 links skipped
[pkg] installed
tinyos> ls /bin
busybox.static
```

Not done: RSA signature verification of the index and package (SHA-1 over HTTP only proves
the file matches the index, which itself came over HTTP), dependency resolution, symlinks, file
modes, and actually running the extracted ELF.

## exec: running a real Alpine binary

`busybox.static` is a static-PIE (`ET_DYN`, `PT_DYNAMIC`, no `PT_PHDR`), so the kernel only has to map
it at a load bias and hand it a Linux-style initial stack; musl relocates itself. Design:

- **Address range.** The child lives at `0x40_0000_0000` (image), `0x41...` (brk), `0x42...` (mmap),
  `0x43...` (stack, 512 KiB), all above the 4 GiB identity map, so remapping never steals kernel
  frames. `paging::map_4k(.., user=true)` sets USER on every level; the identity huge pages stay
  supervisor-only.
- **Auxv stack.** argc, argv, a small environment, then AT_PHDR/PHENT/PHNUM/PAGESZ/ENTRY/RANDOM/EXECFN.
- **Lifecycle.** `run_child` (assembly) parks the caller's callee-saved registers and `rsp`, then `iretq`s
  into ring 3; `child_return` unwinds back into the exec syscall. The child uses a second syscall stack
  (`syscall_stack_b`) because the shell's own pending syscall frame still sits on the first. A ring-3 fault
  while a child is active prints the vector and kills only the child. On exit every page the child
  mapped is unmapped and its frames freed.
- **Linux syscalls.** read/write/writev, open/openat, stat family, lseek, mmap (anonymous), munmap,
  mprotect, brk, arch_prctl (FS base), uname, getcwd, clock_gettime, getrandom, exit/exit_group, plus
  stubs for signals and ids. The dispatcher now receives five arguments (r10 and r8 added to the stub).
- **Shell.** Unknown commands try `/bin/<name>`, then fall back to `busybox.static <name> ...`.

First run, no iteration needed:

```
tinyos> echo hello from busybox
hello from busybox
tinyos> uname -a
Linux tinyos 6.0.0-tinyos #1 x86_64 Linux
tinyos> wc -c /bin/busybox.static
1038696 /bin/busybox.static
```

Gotcha: `Set-Content -Encoding UTF8` in Windows PowerShell wrote a BOM into `syscall.s`, which the
assembler rejected as an invalid character; the file is now written without a BOM.

Not done: `fork`/`clone`/`execve` inside the child (ash cannot run pipelines or external commands),
`/proc`, signals, `poll`, per-process address spaces (the child shares the kernel's CR3).

## A live desktop

The panels were painted once at boot. They now redraw from real kernel state, at most once a second
while the shell waits for input and at every prompt (`gui::refresh_if_due`): the file manager lists `/`
and `/bin` through `fs::list_dir`, the task manager shows the shell plus the running child, the monitor
shows free RAM, kernel image size, store space, uptime and index size, and the network panel shows
link, IP, MAC and mirror. Typed characters now echo to the GUI console as well as serial, backspace
erases, and the keyboard map gained Shift and punctuation. `scripts/shell-test.ps1 -Screenshot` asks
the QEMU monitor for a PNG so the result is captured without a window (`docs/evidence/gui-live.png`).

Three bugs showed up in the first capture: `/bin` appeared twice (the overlay added a directory entry
shadowing the base one), RAM used read 0 (the baseline was captured after the kernel's own statics),
and uptime froze because the APIC timer only ticks in user mode while the shell sits in a syscall.
Uptime now uses the TSC, the duplicate directory is skipped, and the monitor reports the 48 MiB kernel
image separately from page allocations. The idle loop also does `sti; pause; cli` so timer interrupts
are no longer starved while waiting for a key.

## The TinyOS emulator boots TinyOS

QEMU is no longer required. `emu --boot` does the firmware's job in about 600 lines:

1. Load the kernel's PE image at 2 MiB, copy sections, apply the 508 `DIR64` base relocations.
2. Build identity page tables (4 GiB, 2 MiB pages), a three-entry GDT, a one-entry memory map
   (1 MiB to the end of 256 MiB RAM) and a `BootInfo` block (framebuffer, map, image range, APIC clock).
3. Create a WHPX partition with `LocalApicEmulationMode = xAPIC` (property `0x1005`), map RAM and a
   4 MiB framebuffer, set CR0/CR3/CR4/EFER and segment registers for 64-bit mode, and call `efi_main`
   with a null system table. The kernel treats a null table as "direct boot" and takes its memory map,
   framebuffer and APIC frequency from `BootInfo`; with a known frequency it skips PIT calibration.
4. Handle I/O-port exits: a 16550 on `0x3F8`, and a paravirtual doorbell on `0x600`. The kernel writes
   a call record (op, arguments) in its own memory and writes the record's address to the port; the
   emulator performs the operation synchronously and writes the result back. Operations: block read,
   DNS resolve, TCP connect/send/recv/close, power off. There are no queues, interrupts, or PCI.
5. Present the framebuffer in a Win32 window (`StretchDIBits`, 30 Hz) and push `WM_CHAR` bytes into the
   same queue the serial port reads, so the kernel needed no new input driver.

It worked on the first boot attempt:

```
TinyOS kernel (direct boot)
apic: 200000000 ticks/s, initial=2000000
net: host sockets via emulator
elf: entering user program at 0x40008b
tinyos> ls
README
etc
bin
```

and the whole package flow (`pkg update`, SHA-1 verified `pkg install busybox-static`, `echo`, `fetch`)
runs the same under the emulator, using host sockets instead of a NIC. The release zip is
kernel 150 KB + emu 463 KB + disk image 15 KB = 0.25 MB.

Notes and gotchas: the WHPX exit context carries the I/O access size in bytes (not a shift); a
halt with interrupts enabled is idle, with interrupts disabled it means the guest died, and the
run loop reports it; the hypervisor reports the APIC clock as 200 MHz here. A capture of the host
screen taken while testing the window included unrelated personal content; it was deleted before
being committed, and the screenshot path is now `emu --shot <png> <seconds>`, which only reads guest
framebuffer memory.

## A real desktop (windows, pointer, apps)

The panel strip became a compositor. `kernel/src/desktop.rs` draws a wallpaper gradient, desktop
icons, a taskbar with a start menu, and up to eight overlapping windows with title bars, close and
minimise buttons, focus ordering, dragging, and a software pointer. The scene is composed into a
1.3 MiB back buffer and copied to the framebuffer; only the pointer is blitted when nothing changed.
Six apps draw from live kernel state: Terminal (the shell's console), Files (browse `/`, open files,
preview text), Software (search the Alpine index, Install/Remove with progress and errors), Monitor
(memory meters, store, uptime, syscall count, a one-minute history graph), Tasks, and Network (link,
addresses, bytes received, a live connection test).

The emulator gained a mouse: `WM_MOUSEMOVE`/`WM_LBUTTONDOWN`/`WM_LBUTTONUP`/`WM_MOUSEWHEEL` become a
paravirtual op that returns buttons, position and wheel, the host cursor is hidden over the client
area, and the guest draws its own arrow. `--inject "ms:x:y:buttons;..."` scripts the mouse so the
desktop can be tested and captured headlessly.

Three bugs, all found by driving it:

1. **Stack overflow into code.** The two syscall stacks were 16 KiB of zeros emitted inside `.text`
   (so the PE carried them as file bytes, 55 MB image) and the new GUI call depth overflowed them into
   executable memory, producing a `#UD` at a bogus RIP. They are now 128 KiB Rust statics in zeroed
   data, and the kernel image is back to 160 KB.
2. **Recursive clicks.** `click_software` calls `tick(true)` to show progress before a blocking
   download, which re-polled the mouse before the button state was stored and re-entered the click
   handler, firing `Update index` dozens of times. The button state is now stored before dispatch and
   a re-entrancy flag stops nested polls.
3. **Double-click swallowed.** A 150 ms press guard (added for the same problem) blocked the second
   click; it is 40 ms now.

The 5x7 uppercase-only font was replaced by the `font8x8` legacy table (128 glyphs, ~1 KB), drawn at
2x height so lowercase and punctuation render properly.

## PS/2 polling (keyboard and mouse)

Because IRQ1 never arrived (PIC, IOAPIC and i8042 command-byte attempts all failed), the i8042 is now
polled instead: `keyboard::poll_ps2` drains the output buffer, sends scancodes through a set-1
translation with Shift and extended-key handling, and assembles three-byte mouse packets. The
controller command byte keeps IRQ bits clear but must keep the **clock** bits (4 and 5) set, otherwise
the auxiliary device stops sending. Under QEMU the keyboard works through virtio-input (verified: `sendkey l s ret` runs `ls`), while the PS/2 mouse still produces no bytes; under the
TinyOS emulator the mouse arrives through the paravirtual op instead, so this path is unverified and
documented as such.

## /proc and sysinfo

`fs::find` gained a virtual layer: `/proc/meminfo`, `/proc/uptime`, `/proc/version` and `/proc/mounts`
are generated on read from live kernel state (free frames, APIC ticks, image size) and listed by
`getdents`. Syscall 99 fills `struct sysinfo`, which is what busybox actually uses for totals:

```
tinyos> free
              total        used        free      shared  buff/cache   available
Mem:         259496       54176      205320           0           0      205288
```

`uptime` still reports 0 minutes because it uses a different call, and `df` needs `statvfs`; both are
noted as open.

## Dynamic executables and package dependencies

`pkg install nano` now installs what nano needs. The index's `D:` list is walked and every `so:`
dependency is matched against the `p:` provides list of other packages, recursively:

```
apk: musl 415466 bytes        -> /lib/libc.musl-x86_64.so.1 (+ ld-musl symlink)
apk: libncursesw 159438 bytes -> /lib/libncursesw.so.6
apk: nano 163635 bytes        -> /usr/bin/nano
```

Four things had to work for a dynamic binary:

1. **Symlinks.** Tar type `2`/`1` entries became overlay links; `fs::resolve` normalizes a path and
   follows up to eight hops, so `/lib/ld-musl-x86_64.so.1` reaches the real library.
2. **Path normalization.** Two bugs here: dropping the leading `/` made absolute paths relative, and
   a naive separator produced `//usr`. Both were caught by `ls /usr/bin` failing right after install.
3. **PT_INTERP.** `exec` maps the interpreter at `0x45_0000_0000` and starts it, with `AT_BASE` set to
   that base and `AT_ENTRY` to the program's own entry (not the interpreter's ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â that mistake made the
   loader dereference address `0xab`).
4. **File-backed mmap.** musl maps each library from its file descriptor. The kernel now copies file
   contents into the mapping, and the sixth syscall argument (the file offset) is passed through a
   saved register.

```
tinyos> nano --version
 GNU nano, version 9.3
 (C) 2026 the Free Software Foundation and various contributors
```

## Terminal escapes and ioctl

The Terminal window now understands ANSI sequences: a small state machine handles CSI cursor
addressing (`H`, `f`, `A`-`D`), erase (`J`, `K`), and ignores SGR and other finals; `\t`, `\r`,
backspace and scrolling work. `ioctl` implements `TCGETS`, `TCSETS*` and `TIOCGWINSZ` (80x24), so
programs that query terminal attributes no longer fail outright.

Full-screen ncurses programs are still blocked: nano starts (its loader, libraries and terminfo file
are all present) but `setupterm` rejects the entry, and the serial log mangles the binary terminfo
bytes so the failure cannot be inspected from the console. This is recorded as open rather than
guessed at.

## Persistence: a log on the disk

Installed packages now survive reboot. `kernel/src/persist.rs` keeps an append-only log in the disk
image at sector 2048: a superblock ("TFS1", used sectors) followed by records ("REC1", op, path,
owner, data). Replay at boot re-creates the overlay; a successful install or removal rewrites the
whole store as a snapshot (compaction). Block writes go through the emulator doorbell
(`OP_BLK_WRITE`) or legacy virtio-blk, whichever is present, and `make-disk.ps1` now creates a
16 MiB image.

Verified: install `hello`, reboot, `ls /bin` still shows it (`persist: replayed 1 records`).
Open: snapshots of large Alpine packages (busybox-static, 1 MB) were not observed to persist across
reboots in this environment, and the disk file's reported size changed between runs while an
emulator process was being torn down; the cause was not isolated before the session ended. This is
recorded as an open defect rather than claimed as working.

## Persistence, batched block writes, and a known crash

`pkg install` now writes a snapshot of the overlay to an append-only log at sector 2048 (superblock
"TFS1", records "REC1"), replayed at boot. Local packages survive reboot (verified). Block writes are
batched: full 32 KiB chunks go straight from the source, the tail sector by sector. Writing 512 bytes
per doorbell call was both slow and unstable.

**Root cause found: a page-table bug, not a package bug.** `paging::map_4k` walked PML4/PDPT/PD and,
when it met an existing **2 MiB huge page**, treated that page's physical address as if it were a page
table and wrote entries into it. Loading the shell at 0x400000 (inside the identity-mapped region)
therefore overwrote the shell's own code with page-table entries; the damage only showed up once
enough packages had been installed to touch those pages. Two fixes:

1. `next_table` now **splits a huge page**: it allocates a 4 KiB table, fills 512 entries with the
   same base and flags, then descends.
2. The emulator loads the kernel at **64 MiB** instead of 2 MiB, so its 52 MiB image no longer
   overlaps the shell's 4 MiB address; the shell's segments are also mapped from freshly allocated
   frames rather than reusing identity pages, and its entry page is forced executable (it lives in the
   read-only header segment).

With that, installing busybox, running a program, installing nano and running nano all work in one
session, and the child-page unmapping and `munmap` cleanup were restored (they had been disabled
while the real cause was unknown).
Diagnostics added while chasing it are kept because they are generally useful: user faults print the
vector, error code, RIP, CR2 and the mapping of the faulting page, and kernel faults print the stack.

## Editor: writing files from the GUI

A seventh app, **Editor**, edits text files and writes them back. The kernel gained `fs::write_file`
(create or replace an overlay entry owned by "files", then snapshot to disk) and syscall 508
(`path, buffer, length`). The editor keeps a 4 KiB buffer, draws wrapped lines with a blinking cursor,
and supports printable keys, Enter, Backspace, arrows (mapped from Linux key codes 103/108/105/106 to
0x11-0x14), Ctrl+S (0x0B) and Ctrl+Q (0x0C), plus a clickable Save button.

Verified through the GUI only: open Editor from the start menu, type two lines, Ctrl+S (the status
shows "Saved 51 bytes"), reboot, and `cat /notes.txt` prints the text; `ls /` lists it.

Also fixed while testing: the file browser started with an empty directory string instead of "/", so
it listed nothing until a folder was entered.

## File management from the shell

Syscalls 509 (`remove`) and 510 (`mkdir`) join 508 (`write`), all snapshotting the store. The shell
gained `mkdir`, `rm`, `cp` and `mv`, with base files protected (removing `/README` reports
"base files are read-only"). Verified: `mkdir /docs`, `cp /README /docs/readme.txt`,
`cat /docs/readme.txt`, `ls /docs`, `rm`, and after a reboot `/docs` is still there
(`persist: replayed 1 records`).

## Pipelines work

A kernel pipe (64 KiB staging buffer) exists with syscalls 514 (capture stdout), 515 (reset) and
516 (stdin-from-pipe, EOF when empty), plus sendfile (40) because busybox cat uses it. echo hi | cat`ncaptures echo's output and runs cat, but cat sees an empty pipe and the shell's own | handling was
disabled rather than shipped half-working: a pipeline that hangs the shell is worse than one that
is absent. The next step is to find why the captured bytes are not visible to the reader (the capture
flag is global, so the child's writes should land in the buffer).
