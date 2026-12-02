?# TinyOS — Architecture and Implementation Plan

* **Author:** vbs-0
* **Status:** Draft
* **Date:** 2026-12-02
* **Supersedes:** the Alpine-based TinyOS v1 image (kept as reference only)

## 0. Execution Flow Diagram

```mermaid
flowchart TD
    A[Host: QEMU+OVMF / tinyos-emu] -->|UEFI PE| B[kernel/efi_main]
    B --> C[UEFI entry + serial]
    C --> D[kmain: memory, IDT, timer]
    D --> E[virtio-pci probe]
    E --> F[mount ext4 lower + overlay upper]
    F --> G[exec /sbin/init]
    G --> H[init: mount, net, pkg index]
    H --> I{graphical?}
    I -->|yes| J[compositor + GUI apps]
    I -->|no| K[shell on console]
    J --> L[file manager / task manager / monitor / network]
    K --> M[shell + pkg client]
    L --> N[pkg client installs apk from Alpine repos]
    M --> N
```

## 1. Overview

TinyOS is a small x86_64 operating system built from scratch in Rust, assembly and a
small amount of C for third-party ports. It keeps the two properties that made v1 useful —
a tiny image and the ability to install Alpine musl packages — while removing the
dependency on a prebuilt distro userland. It ships with its own emulator so Windows,
Linux and macOS hosts can run the image without QEMU.

## 2. Goals and Non-Goals

Goals:

* Boot to a usable GUI out of the box on the desktop image; console on the base image.
* Base image under 16 MB; desktop image under 96 MB.
* Desktop app budget: compositor 4 MB, file manager 1 MB, task manager 1 MB, monitor 1 MB,
  network panel 1 MB. No browser is bundled; Firefox is installable with `pkg install`
  (about 250 MB) and is not part of the 96 MB image.
* Under 1 GB RAM with four apps open; target under 512 MB.
* Install packages from Alpine repositories without apk-tools.
* Same image runs on bare metal (UEFI, later), QEMU, and the own emulator.

Non-goals:

* Full Linux binary compatibility (we do implement the Linux syscall subset that static
  musl binaries require — see §3.2 and §3.3).
* GPU acceleration; software framebuffer only.
* Multi-user, audio, SELinux, bundled firmware blobs.

## 3. Component Model

### 3.1 Boot (UEFI PE)

* The kernel is a `no_std` `x86_64-unknown-uefi` application exporting `efi_main`.
  UEFI firmware (OVMF in QEMU, or real firmware) loads it from an EFI System Partition.
* Invariants: the entry point must not call boot services before serial is up; the first
  milestone only writes to COM1 and halts.
* Interface: `efi_main(image_handle, system_table) -> usize`.
* Rejected: multiboot2 ELF (QEMU only loads ELF32 multiboot images, and the Rust x86_64
  target emits ELF64); `-kernel` with a bare PE is rejected by QEMU unless it carries a
  bzImage setup header.

### 3.2 Kernel (`kernel/`)

Modules: `serial`, `vga`, `memory`, `interrupts`, `timer`, `process`, `sched`, `elf`,
`virtio` (core + pci + mmio), `net`, `fs`, `overlay`, `syscall`.

* Invariants: `no_std`; no heap before `memory::init`; every driver exposes `probe()` and
  `poll()`; no busy loops longer than 1 ms outside `hlt` (the serial TX wait is the
  documented exception).
* Syscall ABI: Linux-compatible numbers (so stock musl binaries run), `rax` = number,
  args in `rdi, rsi, rdx, r10, r8, r9`, `rcx` and `r11` clobbered by the `syscall`
  instruction, result in `rax`, negative errno on failure.

### 3.3 Userland (`userland/`)

Static musl binaries: `init`, `sh`, `coreutils` subset, `pkg`, `gui`. Because they are
stock musl, the kernel must implement the Linux syscall subset they emit (see §3.2); no
musl fork is required.

* `init` is PID 1: mounts `/`, starts the network, seeds the package index, then starts
  `gui` if a framebuffer exists, otherwise `sh`.
* Invariants: every daemon is a child of `init`; no service manager beyond init; every
  binary must run with an empty environment.

### 3.4 Package client (`pkg/`)

* Reads `APKINDEX.tar.gz` from a configurable Alpine mirror; resolves dependencies with a
  topological sort; verifies RSA signatures; installs into the writable overlay.
* Invariants: never modifies the read-only lower layer; failed installs roll back; every
  installed file is recorded in a manifest for removal.

### 3.5 GUI (`gui/`)

* Single static compositor on the linear framebuffer; immediate-mode widgets; no Wayland.
* Base apps: file manager, task manager, resource monitor, network panel.
* Invariants: 60 fps on 1280x800 software rendering; idle redraw only on input or 1 Hz
  clock; no allocation per frame after startup.

### 3.6 Emulator (`emu/`)

* Rust binary; backends: WHPX (Windows), KVM (Linux), HVF (macOS).
* virtio core with two transports: **virtio-pci legacy** on QEMU q35 (M1), modern PCI on
  bare metal later, **virtio-mmio** inside `emu/` only. The same device drivers bind to
  either transport.
* Primary boot in `emu/`: **direct-boot protocol** (flat ELF, documented entry ABI,
  memory-map pointer). The UEFI shim subset (`GetMemoryMap`, `AllocatePool`, `FreePool`,
  `LocateProtocol(GOP)`, `HandleProtocol`, `ExitBootServices`, `Exit`) is a compatibility
  path, not the primary one. Bundling OVMF is the last-resort fallback.
* QEMU target: q35 + OVMF + `virtio-blk-pci,disable-modern=on`. `-M microvm` cannot boot
  the UEFI PE, so it is not a viable M1 target.
* Invariants: no host kernel driver required beyond the OS hypervisor API; serial output
  to stdout; clean shutdown on guest `hlt` loop or window close.

### 3.7 Execution Model

* User address space: lower half; per-process PML4 with a shared kernel half; W^X mapping
  (NX on data and stack).
* ELF64 loader: validates `PT_LOAD` segments, maps them, sets up the stack, passes
  `argc/argv/envp`.
* Ring 3 entry: `iretq`; syscall entry through `MSR_LSTAR` with `swapgs`; `sysretq` on
  return.
* Scheduler: round-robin with a 10 ms quantum from the local APIC timer; idle task `hlt`s.
* Invariants: no kernel page writable from ring 3; every process has its own PML4; the
  kernel never blocks while holding a run-queue lock.

### 3.8 Network Stack

* virtio-net driver on the shared virtio core; smoltcp for ARP/IPv4/ICMP/UDP/TCP.
* DHCP client in `init`; DNS resolver and HTTP/1.1 client in `pkg`; HTTPS via rustls when
  the mirror is TLS-only.
* Fallback for M3: `pkg` installs from a repo snapshot on the data disk, so the package
  milestone does not block on the network stack.
* Invariants: no packet allocation after queue setup; TCP window bounded by a fixed ring;
  every received length validated before parsing.

### 3.9 Overlay and Persistence

* Lower layer: read-only ext4 image mounted at `/`.
* Upper layer: ext4 on the data disk (`TINYOS-DATA`) mounted at `/overlay`; copy-up on
  first write, whiteout files for deletes.
* `pkg` records installed paths in `/overlay/pkg/manifest/<pkg>`; removal deletes those
  paths and the manifest (rollback).
* Fallback: a flat log-structured FS with the same copy-up semantics if ext4 write support
  is not ready; the overlay interface stays the same.

### 3.10 Crypto and Signatures

* SHA-2 via the `sha2` crate (`no_std`, vendored); RSA PKCS#1 v1.5 via the `rsa` crate or
  a vendored 2048-bit implementation.
* Alpine apk v2 signature format `.SIGN.RSA.<key>.rsa.pub`; trusted keyring ships
  read-only at `/etc/apk/keys/`.
* Invariant: no package is extracted before its signature verifies; unsigned mode is an
  explicit development-only boot flag.

### 3.11 Updates and Rollback

* Two image slots (A/B) on a dedicated boot partition; the loader selects the slot with a
  valid signature and the higher generation number.
* `pkg update-system` downloads a signed image, writes the inactive slot, verifies the
  signature, bumps the generation and reboots; the previous slot stays bootable.
* Invariant: a failed verification never changes the active slot.

## 4. Performance Budgets

| Metric | Target | Measurement |
|---|---|---|
| Base image | < 16 MB | `ls -l` of release artifact |
| Desktop image | < 96 MB | same |
| Boot to shell | < 1.5 s | serial timestamp |
| Boot to GUI | < 3 s | compositor first frame |
| Idle RAM | < 64 MB | `monitor` app |
| 4 apps RAM | < 512 MB | `monitor` app |
| Kernel size | < 2 MB | ELF section sizes |

Instrumentation: the kernel emits serial timestamps at boot stages, and a kernel memory
counter is readable through a syscall before the M4 `monitor` app exists.

## 5. Security Model

* Read-only lower layer; writable overlay is the only mutable state.
* Package signatures verified before extraction; no unsigned installs by default.
* No root password in the base image; `init` starts as root on the console only.
* Threat model: local console attacker (physical access) and network attacker (package
  mirror). GUI apps run unprivileged; only `init` and `pkg` run as root. The console is the
  authentication boundary; a password must be set before networking is enabled.
* Syscalls validate user pointers through a copyin/copyout boundary; SMEP, SMAP and NXE
  are enabled so the kernel never executes or silently writes user pages.

## 6. Build and Reproducibility

* Cargo workspace: `kernel`, `emu`, `pkg`, `userland`, `gui`.
* Kernel target `x86_64-unknown-uefi`; emulator built with the GNU host toolchain because
  the MSVC linker is not installed on this machine.
* `make kernel`, `make emu`, `make image`, `make test`.
* Deterministic builds: `SOURCE_DATE_EPOCH`, `--remap-path-prefix`, no timestamps in
  artifacts.

## 7. Staging Plan and Acceptance Tests

| Stage | Deliverable | Acceptance |
|---|---|---|
| M0 | UEFI kernel + serial | OVMF/QEMU prints `TinyOS kernel (UEFI)` and `boot ok` (done 2026-12-02) |
| M1 | memory, IDT, timer, virtio-blk | reads block 0 from the data disk |
| M2 | init, sh, static coreutils | shell runs `ls`, `cat`, `ps` |
| M3 | pkg client | installs `busybox` from Alpine into overlay |
| M4 | compositor + four apps | GUI at 1280x800, 60 fps, idle 1 Hz |
| M5 | emulator backends | boots the same image on Windows without QEMU |
| M6 | desktop image | boots to GUI out of the box, < 96 MB |

## 8. Risks

* WHPX API surface is large; start with CPU/memory/serial, add devices incrementally.
* ext4 read-only parsing is non-trivial; the overlay falls back to a flat
  log-structured FS with the same copy-up semantics if needed, keeping ext4 for the lower
  layer only.
* Software-rendered GUI performance depends on the framebuffer path; measure early.
* Package compatibility may drift if Alpine changes apk format; pin a mirror snapshot.

## 9. Detailed Implementation Plan (M1)

Scope: exit boot services, own memory, interrupts, timer, virtio-mmio, serial console.
Acceptance: the kernel reads block 0 from the data disk and prints its first 16 bytes.

### 9.1 Tasks

| # | Task | Files | Acceptance |
|---|---|---|---|
| 1 | Capture memory map, `ExitBootServices` | `kernel/src/uefi.rs`, `main.rs` | serial prints `boot services exited`; no firmware calls after |
| 2 | Frame allocator (bitmap over descriptors) | `kernel/src/memory/mod.rs`, `frame.rs` | allocate/free 1000 frames, counters match |
| 3 | Kernel page tables (higher half, W^X) | `kernel/src/memory/paging.rs` | serial prints CR3; kernel keeps running after the switch |
| 4 | IDT + exception handlers | `kernel/src/interrupts/idt.rs` | `int3` prints vector 3 and resumes |
| 5 | APIC timer at 100 Hz | `kernel/src/timer/apic.rs` | tick counter increments, printed once per second |
| 6 | Console abstraction | `kernel/src/console.rs` | `println!`-style macro writes to serial and GOP |
| 7 | virtio-pci legacy probe + virtio-blk | `kernel/src/pci.rs`, `virtio_blk.rs` | reads block 0, prints 16 bytes |
| 8 | Disk run target | `scripts/run-disk.ps1`, `Makefile` | `make run-disk` reaches task 7 output |

### 9.2 Decisions locked for M1

* QEMU runs q35 + OVMF + `virtio-blk-pci,disable-modern=on`; microvm is dropped because
  it cannot boot the UEFI PE.
* `emu/` uses the direct-boot protocol; UEFI PE stays for QEMU/bare metal.
* Data disk: raw 1 MiB image, virtio-blk-pci legacy, queue size 256.

### 9.3 Test commands

```
make kernel
make run-microvm     # expect: virtio-blk: block 0: 54 49 4e 59 4f 53 ...
cargo test -p pkg --lib
```

