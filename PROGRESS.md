# TinyOS progress log

A compact record of what exists, what was verified, and what is open. The detailed narrative,
including every failure and its fix, lives in `docs/case-study.md`.

## Milestones

| Milestone | State | Evidence |
|---|---|---|
| M0 — UEFI boot | done | 160 KB PE, serial console, `boot services exited` |
| M1 — memory, paging, IDT, timer, framebuffer, virtio-blk | done | 52k free frames, NX paging, block 0 `TINYOS` |
| M2 — GDT/TSS, syscalls, ring 3, ELF loader, shell | done | `ring3: exit syscall`, `ls`/`cat`/`ps` |
| M3 — package repo | done | `pkg install`/`remove` with an overlay |
| M4 — desktop | done | 8 apps, mouse, windows, taskbar |
| M5 — emulator | done | WHPX partition; boots the real kernel with no firmware |
| M6 — release image | done | `release/tinyos.zip` (0.29 MB) |

## Features verified

- **Boot**: UEFI PE under OVMF, and direct boot under WHPX (`emu --boot`).
- **Kernel**: memory map, frame allocator, NX paging with huge-page splitting, IDT, APIC timer at
  100 Hz, GDT/TSS, ring 3, ~50 Linux syscalls.
- **Drivers**: virtio-blk (legacy), virtio-net (modern, smoltcp), virtio-input keyboard, polled PS/2,
  paravirtual doorbell for the emulator.
- **Network**: DHCP, DNS, TCP, HTTP/1.0 to the Alpine CDN.
- **Packages**: Alpine **main + community** index (28,674 packages), search with installed marks,
  `so:` dependency resolution, SHA-1 verification, persistent store on disk. `pkg install python3`
  pulls its whole dependency chain, persists across reboot and runs: Python 3.14.10.
- **Programs**: static and dynamic Alpine binaries in ring 3 through musl's interpreter, including
  **python3 3.14.10** (8.5 MB compressed, 698 files, 24 MB extracted) and busybox applets.
- **Shell**: `echo ls ls -l cat ps free df mkdir rm rm -r cp cp -r mv cd pwd fetch pkg sh`, busybox
  applets, pipelines (`ls / | wc -l` = 4), quoted arguments, scripts (`sh <file>`).
- **Files**: `/proc`, `sysinfo`, persistent `/notes.txt` and `/docs`, base files read-only.
- **Desktop**: 8 apps — Terminal, Files, Editor, Browser, Software, Monitor, Tasks, Network — with
  pointer, dragging, maximize/restore, taskbar and start menu. Files opens files in the Editor.
- **Browser**: HTTP, and HTTPS through the emulator's host TLS; strips HTML, wraps and scrolls
  text, clickable links, Back and Reload. Text only: no JavaScript, CSS or images.
- **Sockets and w3m**: a Linux socket layer (TCP, poll/select, a local DNS answerer) lets
  `w3m -dump https://...` run with OpenSSL verifying certificates in userspace.
- **Terminal**: Ctrl+V pastes the Windows clipboard; idle CPU is about 2% of a core.
- **Store**: the Software app searches both repos, installs with dependencies, verifies SHA-1,
  persists, and gives installed packages a **Run** button that launches them in a terminal.
- **Plug and play**: PCI enumeration feeds a device list in Monitor.
- **Dual boot**: `release/install-dualboot.ps1` copies the loader to `\EFI\TinyOS` and creates a
  UEFI boot entry without touching other partitions.
- **License**: Apache 2.0.

## Open items

- **Built-in browser HTTPS needs the emulator** (host TLS); on real hardware only programs with
  their own TLS (w3m) can reach HTTPS sites.
- Terminal escape sequences are incomplete, so full-screen programs do not draw; no up-arrow
  command history in the shell.
- No `fork`/`execve` inside programs: `sh <file>` runs scripts through our shell, but ash cannot
  spawn external commands.
- One shared address space; no per-process page tables or scheduler.
- No RSA signature verification (index SHA-1 only).
- QEMU: keyboard works, PS/2 mouse delivers nothing; the emulator has both.
- Kernel image is ~6 MB. Large buffers (64 MB download, 64 MB extraction, 8 MB index, 16 MB
  replay) are leased only while used and the 96 MB package store grows in 8 MB chunks; peak
  use during an install is about 150 MB above idle. The emulator still provides 768 MB.

## Next

See `docs/designs/0005-roadmap.md`: browser images and CSS, HTTPS/TLS, package store categories,
ACPI and a device registry, the ARM64 split, dirty-rect compositing. GUI Linux applications
(gnome-music, firefox) still need a Linux ABI layer with X11/Wayland and per-process spaces.

## Verification

```
make test    # scripts/smoke-test.ps1
```

Boots under QEMU and drives the shell over a socket serial, then boots under the TinyOS emulator and
repeats the package, exec, pipeline, script and builtin checks. Everything must pass.
- **Browser chrome**: Back (eight-page history) and Reload buttons, status in the footer; verified with `docs/evidence/browser-back.png`.
