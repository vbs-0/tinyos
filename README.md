# TinyOS v2

A from-scratch tiny x86_64 operating system and its own emulator, written in Rust and
assembly. Keeps the two useful properties of TinyOS v1 — a tiny image and Alpine package
compatibility — without depending on a prebuilt distro.

## Layout

```
kernel/    no_std Rust UEFI kernel (efi_main, serial, memory map)
emu/       Rust emulator (WHPX / KVM / HVF backends)
userland/  init, shell, coreutils subset        (planned crate)
pkg/       apk v2 package client                (planned crate)
gui/       framebuffer compositor and apps      (planned crate)
docs/      design documents (EGM artifacts)
```

## Build

```
rustup target add x86_64-unknown-uefi
cargo build -p kernel --release --target x86_64-unknown-uefi
cargo +stable-x86_64-pc-windows-gnu build -p emu --release
```

Kernel image: `target/x86_64-unknown-uefi/release/kernel.efi`

The emulator uses the GNU host toolchain because the MSVC linker is not installed on this
machine.

## Run (QEMU + OVMF)

```
make run
```

Equivalent manual command:

```
qemu-system-x86_64 -machine q35 -m 256 ^
  -drive if=pflash,format=raw,readonly=on,file="C:\Program Files\qemu\share\edk2-x86_64-code.fd" ^
  -drive if=pflash,format=raw,file=edk2-vars.fd ^
  -drive format=raw,file=fat:rw:<repo>\esp -serial stdio -display none -net none
```

`edk2-x86_64-code.fd` with `edk2-i386-vars.fd` is the standard OVMF pairing; the vars
store is architecture-neutral.

Expected serial output:

```
TinyOS v2 kernel (UEFI)
memory map: 98 entries, 12803 MiB
boot ok
```

## Status

M0 done (UEFI boot, serial). M1 in progress:

| Task | State |
|---|---|
| 1. ExitBootServices | done — `ExitBootServices: 0x0` |
| 2. Frame allocator | done — 52,656 free frames (205 MiB), 1000-frame self-test |
| 3. Page tables, W^X | done — `paging: enabled, cr3=0xde23000` (identity W^X) |
| 4. IDT + exceptions | next |
| 5. APIC timer | pending |
| 6. Console (serial + GOP) | pending |
| 7. virtio-mmio + virtio-blk | pending |
| 8. `make run-microvm` | pending |

Latest verified serial output:

```
TinyOS v2 kernel (UEFI)
image: 0xde00000 + 155648 bytes
memory map: 99 entries, 12803 MiB
ExitBootServices: 0x0
boot services exited
frames free: 52656 (205 MiB)
paging: enabled, cr3=0xde23000, 4 GiB identity, NX default
self-test: allocated 1000 frames, distinct=yes, free before/alloc/free: 52656/51656/52656
boot ok
```

## Case study

The full build log — decisions, failures, fixes and evidence — is in
[`docs/case-study.md`](docs/case-study.md). It is updated at every milestone.

## Repository

Local git repository. Build artifacts (`target/`, `esp/`, `*.efi`, `edk2-vars.fd`) are
ignored. See `PROGRESS.md` for the current state and `docs/designs/` for the EGM artifacts
and review reports.
