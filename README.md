?# TinyOS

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
TinyOS kernel (UEFI)
memory map: 98 entries, 12803 MiB
boot ok
```

## Status

| Milestone | State |
|---|---|
| M0 — UEFI boot | done — 27.5 KB kernel, serial console |
| M1 — memory, paging, IDT, timer, framebuffer, virtio-blk | done — block 0 reads `TINYOS` |
| M2 — GDT/TSS, syscalls, ring 3, ELF loader, shell | done — `ls`, `cat`, `ps` |
| M3 — package repo | done — `pkg install` / `remove` with overlay |
| M4 — GUI desktop | partial — four panels + console; virtio-input keyboard drives the shell |
| M5 — emulator | partial — WHPX partition and a real 16-bit guest (`HI`) |
| M6 — release image | done — `release/tinyos.zip` (17 KB) |
| Verification | `make test` — 10 boot checks + WHPX probe, all pass |

Full detail, evidence and open items: `PROGRESS.md` and `docs/case-study.md`.

Latest verified serial output:

```
TinyOS kernel (UEFI)
image: 0xde00000 + 155648 bytes
memory map: 99 entries, 12803 MiB
ExitBootServices: 0x0
boot services exited
frames free: 52656 (205 MiB)
paging: enabled, cr3=0xde22000, 4 GiB identity, NX default
gop: 1280x800, stride=1280, format=1
fb: 1280x800 at 0x80000000, 3 MiB
fb: test pattern drawn
idt: loaded 256 vectors
virtio-blk: pci 2 bar0=0x6000
virtio-blk: queue ready, size=256 avail@4096 used@8192
virtio-blk: block 0: 0x54 0x49 0x4e 0x59 0x4f 0x53 0x0 ...
virtio-blk: ascii: TINYOS..........
apic: 62646860 ticks/s, initial=626468
timer: 100 Hz on vector 32
exception 3 err=0 rip=0xdde6171
int3 returned
self-test: allocated 1000 frames, distinct=yes, free before/alloc/free: 52630/51630/52630
boot ok
paging: user bit set for kernel region (temporary)
syscall: MSRs configured
ring3: entering user mode
hello from ring 3
ring3: exit syscall

# M2: ELF from disk + shell
elf: 9360 bytes from sector 1
elf: entering user program at 0x400000
TinyOS user shell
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
tinyos> exit
[bye]
ring3: exit syscall

# M3: packages (local repo)
tinyos> pkg install hello
[pkg] installed
tinyos> ls /bin
hello
tinyos> cat /bin/hello
#!/bin/sh
echo hello from a TinyOS package
tinyos> pkg remove hello
[pkg] removed

# M4: framebuffer desktop
Four panels (file manager, task manager, monitor, network) plus a console strip.
Screenshot: docs/evidence/gui.png

# M6: release image
make image   -> release/tinyos.zip (kernel.efi + disk.img + run.ps1)

# M5: emulator
emu --whpx   -> whpx: hypervisor present, partition created and set up
emu --guest  -> HI   (real 16-bit guest under WHPX, serial via port 0x3F8)

# Verify everything
make test    -> 10 boot checks + WHPX probe, all PASS
```

## Case study

The full build log — decisions, failures, fixes and evidence — is in
[`docs/case-study.md`](docs/case-study.md). It is updated at every milestone.

## Repository

Local git repository. Build artifacts (`target/`, `esp/`, `*.efi`, `edk2-vars.fd`) are
ignored. See `PROGRESS.md` for the current state and `docs/designs/` for the EGM artifacts
and review reports.

