?# TinyOS — From-Scratch Tiny OS with Own Emulator

* **Author:** vbs-0
* **Date:** 2026-12-02

## Overview

TinyOS is a from-scratch operating system plus a companion emulator. The current
TinyOS (12 MB) boots a Linux 6.12 kernel with an Alpine/BusyBox userland. This build removes the
distro dependency: own kernel (Rust + assembly), own init and userland (Rust/C), own
package client that still installs Alpine-compatible musl packages, own framebuffer GUI
(file manager, task manager, resource monitor, network panel), and own emulator in Rust
for Windows/Linux/macOS.

## Analysis

Four contradictions drive the design:

1. **Tiny vs GUI.** A compositor, toolkit, fonts and apps are the largest binary cost.
   Resolution: one static compositor, immediate-mode toolkit, no Wayland/X11, 3–5 apps
   in the desktop image, bitmap font subset.
2. **From-scratch vs package compatibility.** Writing a libc and package format from zero
   is out of scope. Resolution: use musl (open source) and keep apk v2 package
   compatibility; the resolver/installer is ours, apk-tools is not used.
3. **Emulator vs lag-free.** A pure interpreter cannot be lag-free. Resolution:
   virtualization backends (WHPX on Windows, KVM on Linux, HVF on macOS) with a tiny
   virtio-mmio device model; a pure interpreter is only a fallback for hosts without a
   hypervisor API.
4. **Out-of-box GUI vs image size.** Ship two images: `base` (console, target < 16 MB) and
   `desktop` (GUI + apps baked, target < 96 MB).

Ideal Final Result: one binary per role (kernel, init, pkg, gui), no dynamic linking in the
base, one config file, no daemons beyond init.

## Goals vs. Non-Goals

* **In-Scope Goals:** boot to GUI on QEMU and on the own emulator; own kernel, init, shell,
  package client and GUI; install Alpine musl packages; file manager, task manager,
  resource monitor, network panel; < 1 GB RAM with 4 apps; base image < 16 MB.
* **Out-of-Scope Non-Goals:** Linux syscall/binary compatibility, GPU acceleration,
  multi-user, SELinux, audio, bundled Wi-Fi firmware, bare-metal macOS.

## Alternatives Weighed

* **Keep the Alpine-based v1** — rejected by author: the goal is to remove the distro
  dependency.
* **Wayland + existing toolkit** — rejected: size and complexity; a framebuffer compositor
  covers the required apps.
* **Bundle QEMU** — rejected: ~200 MB, contradicts the tiny-emulator goal.
* **Pure assembly OS** — rejected: unmaintainable; assembly is used only for boot and
  context switches.

## Key Decisions & Staging for Next Steps

* Boot protocol: UEFI PE (boots under OVMF in QEMU and on real firmware); the emulator will
  provide a minimal UEFI shim.
* Kernel: `no_std` Rust, identity-mapped first GiB with 2 MiB pages, COM1 serial first.
* Devices: virtio-mmio (block, net, console, input) plus a linear framebuffer.
* Storage: ext4 read-only lower layer with a writable overlay for persistence.
* Packages: apk v2 archives from Alpine repos, signature-checked, installed by our client.
* Staging: M0 skeleton/boot → M1 kernel drivers → M2 init/userland → M3 pkg → M4 GUI →
  M5 emulator backends → M6 desktop image.

