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
  applets, pipelines (`ls / | wc -l`), quoted arguments, scripts (`sh <file>`).
- **Files**: `/proc`, `sysinfo`, persistent `/notes.txt` and `/docs`, base files read-only.
- **Desktop**: 8 apps — Terminal, Files, Editor, Browser, Software, Monitor, Tasks, Network — with
  pointer, dragging, maximize/restore, taskbar and start menu. Files opens files in the Editor.
- **NetSurf**: Alpine's netsurf-framebuffer runs in a TinyOS window through a 17 KB SDL 1.2 shim;
  CSS, tables and HTTPS pages render (`docs/evidence/netsurf-https.png`). No JavaScript.
- **tinyweb**: our own browser engine (`tinyweb/`, safe `no_std` Rust, 9 tests) and its TinyOS
  window (`apps/tinyweb`, run `tinyweb <url>`): HTML, CSS cascade, block/inline/table layout, links,
  scrolling, address bar. Hacker News renders (`docs/evidence/tinyweb-hn.png`). No JavaScript,
  floats, flex/grid or images yet.
- **Browser**: under the emulator it shows the real page, drawn by the PC's Chrome or Edge through
  the DevTools protocol (JavaScript, CSS, images, sign-ins; pointer, wheel and keys forwarded;
  `docs/evidence/browser-google-search.png`, `scripts/web-test.py`). Without a host browser, and on
  real hardware, it falls back to a text renderer: HTTP/HTTPS, links, Back and Reload, no scripts.
- **Sockets and w3m**: Linux TCP and DNS on the emulator let w3m verify HTTPS certificates in
  userspace. The full-screen browser stays open, follows links and returns to the shell on `q`.
- **Terminal**: `/dev/tty`, canonical and raw input, arrow keys, Up/Down shell history, ANSI
  colors and cursor controls, alternate screen and window size queries. Ctrl+V pastes the
  Windows clipboard at the shell; idle CPU is about 2% of a core.
- **Store**: the Software app searches both repos, installs with dependencies, verifies SHA-1,
  persists, and gives installed packages a **Run** button that launches them in a terminal.
- **Plug and play**: PCI enumeration feeds a device list in Monitor.
- **Dual boot**: `release/install-dualboot.ps1` copies the loader to `\EFI\TinyOS` and creates a
  UEFI boot entry without touching other partitions.
- **License**: Apache 2.0.

## Open items

- **Browser limits**: built-in HTTPS uses emulator host TLS; w3m's own TLS works over the
  emulator-backed Linux sockets. w3m, NetSurf and the text fallback run no JavaScript; full modern
  pages need the host web view, so on real hardware they are out of reach until TinyOS has its own
  JavaScript-capable engine.
- No `SIGWINCH` for programs already running when the window resizes. Linux `pipe` and
  `pipe2` are not implemented; the shell's staging-buffer pipelines are separate.
- No `fork`/`execve` inside programs: `sh <file>` runs scripts through our shell, but ash cannot
  spawn external commands.
- One shared address space; no per-process page tables or scheduler.
- No RSA signature verification (index SHA-1 only).
- QEMU: keyboard works, PS/2 mouse delivers nothing; the emulator has both.
- Kernel image is ~6 MB. Large buffers (64 MB download, 64 MB extraction, 8 MB index, 16 MB
  replay) are leased only while used and the 96 MB package store grows in 8 MB chunks; peak
  use during an install is about 150 MB above idle. The emulator still provides 768 MB.

## Next

Next is per-process address spaces and scheduling, then real-hardware input/network drivers
and a package trust model. See `docs/designs/0005-roadmap.md` for the browser path and other
work. GUI Linux applications such as Firefox still need more Linux compatibility and graphics support.

## Verification

```
make test    # scripts/smoke-test.ps1
```

Boots under QEMU and drives the shell over a socket serial, then boots under the TinyOS emulator and
repeats the package, exec, pipeline, script and builtin checks. Everything must pass.
- **Interactive browser test**: `python scripts/w3m-test.py release/disk.img` follows a local
  HTTP link in w3m, quits, and checks Up/Down command history. It uses a copy of the disk.
- **Timer test**: `python scripts/timer-test.py release/disk.img` fails if the guest's 100 Hz timer
  runs slow; a slow timer made the pointer lag and swallowed short clicks.
- **Browser chrome**: Back (eight-page history) and Reload buttons, status in the footer; verified with `docs/evidence/browser-back.png`.
