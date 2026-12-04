# TinyOS

A from-scratch x86_64 operating system and its own tiny Windows emulator, written in Rust and
a little assembly. It boots to a desktop, downloads real Alpine Linux packages, verifies them,
and runs the programs inside them. Installed software is stored separately in `disk.img`.

![TinyOS desktop: editor, files, software, monitor](docs/evidence/editor.png)

## Try it (Windows, no QEMU)

Requirements: Windows 10/11 with the "Windows Hypervisor Platform" feature enabled.

Double-click `TinyOS.exe` with the current `kernel.efi`, `emu.exe` and `disk.img` next to it. The
launcher starts the Windows Hypervisor Platform emulator without a console window. `tinyos.zip`
contains the same launcher and files for copying elsewhere.

```
tinyos> pkg update
tinyos> pkg install busybox-static
tinyos> echo hello from busybox
tinyos> seq 1 5
tinyos> wc -c /bin/busybox.static
```

`pkg install` downloads the real `.apk` from the Alpine CDN, checks its SHA-1 against the
repository index, extracts it, and the shell then runs its binaries as ordinary Linux programs.

## Browse the web

The Browser app shows real websites: the emulator runs the Chrome or Edge on your PC in the
background and shows its picture in the TinyOS window (JavaScript, CSS, images, sign-ins). It falls
back to a text renderer when no Chrome or Edge is installed. For an interactive text browser with
TLS verified in the guest:

```sh
pkg update
pkg install w3m
w3m https://example.com/
```

Use Tab and Enter to follow links and `q` to return to the shell. w3m runs no JavaScript.

## What exists

| Area | State |
|---|---|
| Kernel | `no_std` Rust UEFI image: memory map, frame allocator, NX page tables, IDT, GDT/TSS, APIC timer, ring 3, syscalls |
| Boot paths | UEFI (QEMU + OVMF, real firmware) and direct boot under the TinyOS emulator |
| Emulator | WHPX partition, PE loader with relocations, long-mode vCPU, 16550 serial, paravirtual disk and sockets, Win32 framebuffer window, `--shot` PNG capture |
| Drivers | virtio-blk, virtio-net (modern, smoltcp), virtio-input keyboard, polled PS/2, paravirtual doorbell |
| Network | DHCP, DNS, TCP, HTTP/1.0 (smoltcp) on QEMU; host sockets via the emulator |
| Packages | Alpine `APKINDEX` (5,964 packages), search, SHA-1 verified install and remove, dependencies, persistent store on disk |
| Programs | static-PIE Linux ELF in ring 3 with a ~35-call Linux syscall subset; busybox applets run |
| Shell | `echo ls -l cat ps free df mkdir rm rm -r cp cp -r mv cd pwd fetch pkg sh`, busybox applets, pipelines, scripts |
| Desktop | windows, pointer, taskbar, start menu, eight apps: Terminal, Files, Editor (writes files), Software (installs packages), Monitor, Tasks, Network |

## Run under QEMU instead

```
make run-disk        # or: release/run-qemu.ps1
```

## Build

```
rustup target add x86_64-unknown-uefi
rustup target add x86_64-unknown-uefi --toolchain stable-x86_64-pc-windows-gnu
cargo +stable-x86_64-pc-windows-gnu build -p kernel --release --target x86_64-unknown-uefi
cargo +stable-x86_64-pc-windows-gnu build -p emu --release
scripts/make-image.ps1      # builds everything and writes release/tinyos.zip
```

The GNU host toolchain is used because the MSVC linker is not installed here and smoltcp and
miniz_oxide pull in build scripts that need a host linker.

## Test

```
make test    # scripts/smoke-test.ps1
```

Boots under QEMU and drives the shell over a socket serial (ls, cat, ps, pkg, fetch against the
real internet, install and run busybox, a failing host, an unknown package), then boots under
the TinyOS emulator and repeats the core flow. Everything must pass.

## Layout

```
kernel/    no_std Rust kernel: boot, memory, paging, interrupts, drivers, net, apk, exec, gui
user/      ring-3 shell (loaded from the disk image)
emu/       Windows emulator: WHPX boot, devices, window, screenshot
scripts/   build, disk image, release and test harnesses
docs/      design (EGM), drift reports, reviews, case study, evidence images
release/   tinyos.zip (kernel, emu.exe, TinyOS.exe launcher, disk image)
```

## Honest limits

- No `fork`/`clone`/`execve` inside programs: busybox applets and pipelines work, and `sh <file>`
  runs scripts through our own shell, but ash itself cannot spawn external commands.
- One address space shared with the kernel (programs live in a separate virtual range, but there
  is no per-process page table or scheduler yet).
- Package signatures are not verified; only the SHA-1 from the index is checked, and the
  index itself arrives over HTTP. Both HTTPS browsing paths were verified in the emulator.
- The Editor opens from the start menu, and double-clicking a file in Files opens it there.
- The emulator supports one vCPU with keyboard and mouse. Under QEMU the keyboard works but the
  PS/2 mouse delivers no packets, so the desktop there is keyboard-only.
- w3m works in the full-screen terminal. Live resize notifications to running apps are not implemented.
- Memory: package storage grows on demand, and large download and extraction buffers are
  allocated only when needed.

The plan for the browser, store, plug and play, dual boot and mobile: `docs/designs/0005-roadmap.md`.
Details, evidence and the failures that shaped each step: `docs/case-study.md`,
`PROGRESS.md`, and the design and review documents under `docs/designs/`.

## License

Apache License 2.0. See `LICENSE`.
- `cat` takes several files; `cd` with no argument returns to `/`; `rm`/`cp`/`mv` handle directories with `-r`.
