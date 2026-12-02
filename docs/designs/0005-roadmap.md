# Roadmap after M7 — from a working OS to a product

This document turns the remaining asks into concrete, ordered work. Each item names what exists,
what is missing, and the first step that can be verified. Nothing here is claimed as done.

## 1. Browser

**Exists:** `kernel/src/desktop.rs` browser app: URL bar, Reload, HTTP fetch through the kernel's
client, HTML tag stripping, whitespace collapsing, line wrapping, wheel/arrow scrolling. It renders
`info.cern.ch/hypertext/WWW/TheProject.html` (HTTP 200, 2,217 bytes).

**Missing:** images, CSS, forms, links, history, tabs, HTTPS.

**Order:**
1. **Links**: collect `<a href>` targets while rendering; Tab cycles them, Enter navigates. This makes
   the browser actually browse.
2. **Images**: decode PNG (we already have a stored-deflate PNG writer; the inverse needs an inflate,
   which miniz_oxide already provides) and draw them inline.
3. **CSS subset**: inline `style` and `<style>` blocks for color, size, bold; ignore the rest.
4. **Forms**: `<input>`/`<button>` with GET submission.
5. **HTTPS**: see §6.

## 2. Store

**Exists:** the Software app: Alpine index search, Install/Remove, dependency resolution, SHA-1
verification, persistent installs. It is a real package store with a GUI.

**Missing:** categories, screenshots, a "Launch" button, and any GUI application that can actually run
(Firefox needs a full Linux userland: X11/Wayland, dozens of libraries, hundreds of syscalls).

**Order:**
1. **Launch installed programs** from the store (spawn through the existing exec path).
2. **Featured list** with the packages that do work today (busybox applets, nano, curl's deps).
3. **Our own apps as packages**: ship Editor/Browser as installable `.tar` payloads.
4. **Firefox feasibility**: a compatibility layer for the syscalls Firefox needs is a project of its
   own; the honest path is our own apps plus a curated store, not a claim of Firefox support.

## 3. Plug and play

**Exists:** PCI scan (bus 0), virtio-pci (blk, net, input), virtio-mmio planned for the emulator,
paravirtual doorbell.

**Missing:** a device manager, ACPI enumeration, hotplug, driver binding by ID.

**Order:**
1. **Device registry**: enumerate PCI functions, match against a driver table, record bound devices
   and expose them in the Monitor app.
2. **ACPI**: parse the RSDP/XSDT, walk the namespace for `PNP0A03` (PCI host) and `PNP0C0F` (interrupt
   links); this is the prerequisite for real hardware and for ARM64 (where the device tree plays the
   same role).
3. **Hotplug**: virtio-pci status changes and the PCIe slot registers; at minimum, rescan on demand.
4. **virtio-mmio**: discover transports from the device tree/ACPI and reuse the existing drivers.

## 4. Dual boot with Windows

**Exists:** the kernel is a UEFI PE; OVMF boots it from an ESP; the emulator loads the same PE.

**Missing:** an installer, a boot entry, and a safe partition story.

**Order:**
1. **ESP layout**: `/EFI/TinyOS/BOOTX64.EFI` plus `disk.img`; the kernel already loads the user
   program from the disk image, so the ESP only needs the PE.
2. **Boot entry**: write a `Boot####` variable with `efibootmgr`-style NVRAM access (SetVariable is
   available before `ExitBootServices`); a Windows `bcdedit` entry can also point at the PE.
3. **Installer**: a small Windows program (or a PowerShell script) that copies the files and creates
   the entry; never touches existing partitions.
4. **Fallback**: the current `run.cmd` stays the no-risk path.

## 5. Mobile (ARM64)

**Exists:** x86_64 only; the architecture-specific parts are isolated in `paging`, `gdt`, `interrupts`,
`apic`, `syscall.s` and the drivers.

**Missing:** an ARM64 port.

**Order:**
1. **Split the kernel by architecture**: move x86_64 code under `arch/x86_64/`, define a small
   platform trait (console, timer, interrupt controller, MMU).
2. **ARM64 boot**: device tree parsing, MMU with 4 KiB granule, GICv3, generic timer.
3. **Display**: simple framebuffer from the device tree (most phones expose one to the bootloader).
4. **Input**: a touch controller driver; the desktop already works with a pointer abstraction.
5. **Emulator**: QEMU `-M virt` first, then a phone bootloader (ABL) path as a research item.

## 6. Security and updates

**Missing:** TLS, package signatures, A/B updates.

**Order:**
1. **SHA-256 + RSA verify** of the index signature using the Alpine public key shipped in the image.
2. **HTTPS**: a minimal TLS 1.3 client is a large project; the pragmatic step is signature
   verification over HTTP first, then TLS via a vetted implementation.
3. **A/B slots**: two kernel partitions plus a boot counter, as described in the architecture doc.

## 7. Desktop performance

**Done:** the scene no longer redraws on every mouse move (an always-true condition forced it);
hover states refresh at 10 Hz and the pointer blits independently. Windows gained maximize/restore.

**Next:**
1. **Dirty rectangles**: track damaged regions per frame instead of blitting the whole screen.
2. **Double buffering per window**: compose only changed windows.
3. **Frame pacing**: a 60 Hz timer instead of polling `rdtsc` on every syscall.

## 8. What "done" means

The OS is done for this scope when: it boots on UEFI and in the emulator, the desktop is usable with
a mouse, packages install and persist, programs run, the browser renders real pages with links, the
store launches what it installs, devices are enumerated and bound, and a Windows dual-boot install is
a one-command operation. Items 1–7 above are ordered to reach that.
