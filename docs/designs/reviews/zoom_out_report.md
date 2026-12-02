# Stage 5 — Initial Zoom Out Review

Target: `docs/designs/0001-tinyos-v2-architecture.md` (full file, 208 lines)
Lenses: egm-zoom-out, egm-inventive-catalyst

## Findings

### 🔴 Desktop image budget contradicts the GUI requirement
§2 sets the desktop image under 96 MB and §3.5 requires a compositor plus file manager,
task manager, resource monitor and network panel. A Firefox-class browser alone exceeds
200 MB installed. The document never states which browser (if any) ships, nor an app-size
budget. Either the 96 MB figure is wrong or the app list is not implementable.

### 🔴 Two boot worlds, one of them a mini-firmware
The QEMU path boots a UEFI PE through OVMF. The own emulator must implement
`GetMemoryMap`, `AllocatePool/FreePool`, `LocateProtocol(GOP)`, `HandleProtocol`,
`ExitBootServices`, PE loading, long-mode entry and a memory map — per hypervisor backend.
That is most of a small firmware, which contradicts the "tiny emulator" goal in §1.

Inventive fix: give the kernel a **direct boot protocol** (flat ELF plus a documented
entry ABI and a memory map pointer) for the own emulator, and keep UEFI only for QEMU and
bare metal. One kernel binary can carry both entry points.

### 🟡 virtio-pci doubles driver work; QEMU microvm removes the need
§3.6 now mandates virtio-pci for QEMU and virtio-mmio for the emulator. QEMU's `microvm`
machine exposes virtio-mmio on x86 with no PCI bus. Using `-M microvm` for the QEMU target
keeps one transport (virtio-mmio) across QEMU, the emulator and bare metal, and removes
PCI enumeration and MSI-X from M1.

### 🟡 The Linux syscall subset is unbounded
§2/§3.2 adopt Linux-compatible syscalls for musl, but the document lists no syscall table,
no handling for `clone`, `mmap`, `futex`, `rt_sigaction`, `arch_prctl`, or TLS. Define a
closed first table (about 40 calls), a syscall test binary, and a rule for what happens on
an unimplemented call.

### 🟡 "From scratch" is undefined
The stack includes musl, smoltcp, rustls, sha2, rsa and cargo crates. State the boundary:
kernel, init, pkg, gui and build tooling are ours; musl, smoltcp and the crypto crates are
third-party and pinned. Without this, "from scratch" cannot be verified.

### 🟢 Diagram drift
§0 still says `virtio-mmio probe` (line 15) and `installs apk` (line 24), contradicting
§3.6 (virtio-pci) and §3.4 (apk v2 format, not apk-tools). The diagram also omits the ESP
and data-disk artifacts.

### 🟢 Budget instrumentation
Fixed by the added instrumentation paragraph, but the `monitor` app is still the named
measurement tool in the table before it exists at M4.

## Verdict

The design is directionally coherent, but the image budget, the emulator boot model and
the syscall scope are unresolved contradictions, not implementation details.
