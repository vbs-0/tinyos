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
  100 Hz, GDT/TSS, ring 3, ~50 Linux syscalls. `mremap` growth keeps the mmap bump pointer above
  the grown mapping, so musl's realloc of large buffers cannot be overwritten by the next mmap
  (found through the smashkarts.io crash: PNG decode vectors aliased each other).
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
- **Windows launcher**: `release/TinyOS.exe` is a GUI-subsystem icon launcher that starts
  `emu.exe` with `kernel.efi` and `disk.img` beside it, with no console window and no `.cmd` file.
- **Loading that does not freeze**: the browser runs HTTP and HTTPS on a worker thread in the
  emulator (syscalls 530-534) while keeping its window alive. A progress bar, spinner and byte
  counter animate in the toolbar, Escape/Stop cancels, and the guest HTTP client handles redirects,
  cookies, gzip/deflate and every method. Long URLs (2048 bytes) no longer truncate.
- **Parallel resources and a page cache**: image requests start as one batch and are collected
  together rather than one round trip each. On Wikipedia's Rust article in the guest this cut the
  image phase from 3.1 s to 360 ms (23 images) and the whole load from about 3.8 s to 1.45 s.
  Back/Forward stores the last eight pages with their HTML and encoded image bytes, snapshotted
  when the page is left so the scroll position is the real one. Pages whose own scripts navigate
  away (redirectors, game loaders) earn no history entry unless the user interacted with them -
  the same intervention Chrome ships - so Back neither loops nor re-runs loader scripts, and a
  reloaded entry that now redirects elsewhere is dropped instead of re-pushed.
- **Interaction costs**: pointer hover restyles only consider rules that read the state which
  actually changed, so a bare `:focus` rule (Wikipedia ships one) no longer restyles the whole
  document on hover: a hover change over a link costs about 2 ms instead of 15 ms, and hovering
  plain content costs nothing. Sibling-combinator dynamic rules (`.x:hover + .y`) restyle
  correctly. Pages that set `html, body { height: 100% }` (Wikipedia among them) keep their
  in-flow content in the scroll extent instead of clipping the page to the viewport.
- **Honest process stats**: `kernel/src/proc.rs` samples the 100 Hz timer's interrupted ring, so
  `ps`, Monitor and Tasks show measured per-process CPU and resident pages instead of the old
  hardcoded rows. Total RAM comes from the UEFI map (767 MiB on the default VM), and idle time is
  counted separately.
- **NetSurf**: Alpine's netsurf-framebuffer runs in a TinyOS window through a 17 KB SDL 1.2 shim;
  CSS, tables and HTTPS pages render (`docs/evidence/netsurf-https.png`). No JavaScript.
- **tinyweb**: our own browser engine (`tinyweb/`, safe `no_std` Rust, 75 tests) and its TinyOS
  window (`apps/tinyweb`, launched by the Browser app): HTML parser (full entity table, table
  foster parenting, `<template>`, fragments, charset sniffing), DOM with mutation, queries and form
  state, CSS cascade (rule index, shared styles, `var()`, `calc()`, `:not`/`:is`/`:nth-*`,
  `::before`/`::after`, `@media`/`@supports`/`@import`), layout (floats, `position`, `z-index`
  layers, inline boxes on baselines, inline-block, flexbox, grid, tables with spans, overflow
  clipping), painting (gradients, rounded corners, shadows, background images, opacity, fixed
  layer), forms (focus, caret, typing, checkboxes, radios, select, submit), and a no-`unsafe`
  HTTP/1.1 client (keep-alive, chunked, gzip/deflate, redirects, cookies). Text display items
  reference DOM byte ranges, and visible pages rasterize into content-hashed tiles.
  Hacker News and modern flex/grid pages render (`docs/evidence/tinyweb-hn.png`). rust-lang.org
  renders section by section with its real sticky-footer column-flex layout
  (`docs/evidence/tinyweb-rustlang.png`): flex items follow CSS Flexbox 4.5 and never shrink
  below their content height, so tall content overflows instead of overlapping the next section.
- **JavaScript**: Boa (pure Rust) runs page scripts in the Browser app through a small native DOM
  bridge plus a JS prelude (events, timers, `fetch`, `XMLHttpRequest`, storage, `URL`). Verified in
  the guest with `tinyweb/pages/jstest.html` (11 checks, a click handler, `fetch` over TCP). No
  WebGL, canvas drawing, WebAssembly or ES modules.
- **Browser**: the desktop Browser is the tinyweb engine as a program window (no Chrome, Edge or
  any embedded engine): address bar, Back, links, wheel/keys, images, forms, JavaScript, plain
  http through its own client and HTTPS through the kernel's host-TLS offload (GET only until the
  emulator offers a raw TLS stream). The kernel's in-kernel text browser and the old host webview
  are removed.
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
