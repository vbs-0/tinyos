# Roadmap after M7 — from a working OS to a product

This document turns the remaining asks into concrete, ordered work. Each item names what exists,
what is missing, and the first step that can be verified. Nothing here is claimed as done.

## 1. Browser

**Exists:** the Browser launches tinyweb as a program window: static HTML/CSS, tables, images,
links, Back and Reload, HTTPS through the host TLS offload. NetSurf runs in a TinyOS window and w3m
runs in the Terminal. None of the three executes JavaScript; the old host Chrome/Edge webview was
removed because embedding a mainstream engine contradicts the owned-engine thesis.

**Gap:** modern sites need scripting. Closing it means a JavaScript engine (QuickJS, Duktape or
mujs are small and already in Alpine) wired into tinyweb's DOM, or a larger engine port once
processes, threads and isolation exist.

**Next milestone:** keep the text paths small. Build per-process address spaces and scheduling
before running a graphical browser engine on untrusted pages, then provide the graphics,
input and Linux interfaces the chosen engine needs.

**Proof of a graphical browser:** render a page with CSS and images and interact with a
JavaScript control that changes the page. Port a maintained engine rather than extending the
kernel's tag stripper into a second web engine. Test isolation separately; rendering the page
does not establish that it is safe to use.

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
4. **Fallback**: the current `TinyOS.exe` launcher stays the no-risk path.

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

**Missing:** authenticated package metadata and payloads, safe update/rollback, and built-in
HTTPS on real hardware.

**Order:**
1. **Trust model**: ship trusted repository keys, define rotation, and authenticate both the
   index and package payloads. A checksum from an unsigned index is not a signature.
2. **HTTPS**: use a vetted implementation where host TLS offload is unavailable.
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
