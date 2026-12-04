# TinyOS

A from-scratch x86_64 operating system and its own tiny Windows emulator, written in Rust and
a little assembly. It boots to a desktop, downloads real Alpine Linux packages, verifies them,
and runs the programs inside them. The OS itself (kernel, desktop and shell) is about 1 MB; the emulator adds 0.5 MB. Software
you install from the store lives on the disk image.

![TinyOS desktop: editor, files, software, monitor](docs/evidence/editor.png)

## Try it (Windows, no QEMU)

Requirements: Windows 10/11 with the "Windows Hypervisor Platform" feature enabled.

Double-click `release\TinyOS.exe`. It starts `emu.exe` with `kernel.efi` and `disk.img` beside
it, without opening a console window. On a fresh checkout, build those files first (see Build).
`release\tinyos.zip` contains the same launcher and files for copying elsewhere.

The launcher opens the TinyOS desktop in the Windows Hypervisor Platform emulator; click the
window and type.

```
tinyos> pkg update
tinyos> pkg install busybox-static
tinyos> echo hello from busybox
tinyos> seq 1 5
tinyos> wc -c /bin/busybox.static
```

`pkg install` downloads the real `.apk` from the Alpine CDN, checks its SHA-1 against the
repository index, extracts it, and the shell then runs its binaries as ordinary Linux programs.

## tinyweb: our own browser engine

Run `tinyweb https://news.ycombinator.com/` in Terminal. It opens a window drawn by **tinyweb**, an
HTML and CSS engine written from scratch in safe Rust (`tinyweb/`), not a port. HTTP and HTTPS both
go through its own client: keep-alive, chunked bodies, gzip and deflate, redirects, cookies, form
POST. The emulator runs the actual transfers on a worker thread (TLS included), so loading never
freezes the window and the guest follows every redirect and keeps the cookie jar. It applies
external stylesheets, lays out blocks, inline text with baselines, floats, `position`, flexbox, grid,
tables (`rowspan`, `colspan`), lists and form controls, paints gradients, rounded corners, shadows
and background images, and handles the address bar (Ctrl+L), the wheel, Space and `b` to page,
links, text fields, checkboxes, selects, form submission and Backspace for Back.

Images and pages are cached the way real engines do it. All image requests start first and are
collected as a batch, instead of one network round trip per image: on the Wikipedia Rust article
the image phase dropped from 3.1 s to 360 ms (23 images, measured in the guest). Back/Forward keeps
the last eight pages with their HTML and image bytes, so going back does not re-download the page or
re-run its loader scripts. Pointer movement restyles only the part of the document that can match
the hovered element; it used to restyle every node.

![Hacker News in tinyweb](docs/evidence/tinyweb-hn.png)

Pages run JavaScript: the Browser embeds [Boa](https://github.com/boa-dev/boa), a pure-Rust
ECMAScript engine, with a DOM bridge (`apps/tinyweb/src/js.rs`, `prelude.js`): `document`, elements,
`querySelector`, `innerHTML`, `classList`, `style`, events with capture and bubbling, timers,
`fetch`, `XMLHttpRequest`, storage, `URL` and friends. There is no WebGL, canvas drawing, WebAssembly
or ES module support, so games and heavy web apps (Smash Karts, for one) still cannot run. The engine
is a separate crate with its own workspace and README, so `tinyweb/` can be published as its own
repository unchanged (`git subtree split -P tinyweb`).

## The Browser app

Open **Browser** (desktop icon, start menu or the Software store) and the desktop launches the
tinyweb browser as a program: the address bar, Back button, links, scrolling and images are all the
engine above, drawn into a normal desktop window. There is no Chrome or Edge anywhere.
`python scripts/vm-run.py "tinyweb http://127.0.0.1:8765/jstest.html"` boots the VM headless and
prints what the guest says (serve `tinyweb/pages` with `python -m http.server 8765`).

## NetSurf in a window

For pages that need CSS support beyond tinyweb's, TinyOS also runs
Alpine's **NetSurf framebuffer** build, with a small SDL shim that draws into a TinyOS window:

```sh
pkg update
pkg install netsurf-framebuffer
netsurf-fb -f sdl -w 800 -h 560 https://example.com/
```

The SDL 1.2 shim ships inside the kernel image (`kernel/assets/libSDL-1.2.so.0`), so there is
nothing to download after the package install. `python scripts/setup-netsurf.py release/disk.img`
does the install and a render check in one go. NetSurf has no JavaScript engine, so JavaScript-only
sites (Google, most web apps) do not work in it; static and server-rendered pages do. It is the
in-OS engine, so it works on real hardware too.

## Browse the web

Open **Browser** from the TinyOS menu and enter a URL. It shows static HTML as text with
clickable links, Back and Reload. HTTPS in this app uses the Windows emulator's TLS.

For an interactive text browser inside TinyOS, open Terminal and run:

```sh
pkg update
pkg install w3m
w3m https://example.com/
```

Use Tab or the arrow keys to navigate, Enter to follow a link, and `q` to quit. w3m verifies
HTTPS certificates with its own OpenSSL. w3m and NetSurf run no JavaScript; use the Browser app
in the emulator for pages that need it. See [w3m in TinyOS](docs/evidence/w3m-interactive.png) and
[HTTPS link navigation in Browser](docs/evidence/browser-https-links.png).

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

With the emulator and kernel built, `python scripts/w3m-test.py release/disk.img` checks
interactive link navigation, clean exit and shell history on a copy of a disk with w3m installed.
`python scripts/timer-test.py release/disk.img` checks that the guest timer, which drives mouse
polling while the shell is idle, ticks at 100 Hz.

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
- Package signatures (RSA) are not verified; only the SHA-1 from the index is checked, and the
  index itself arrives over HTTP. Both HTTPS browsing paths have been verified in the Windows
  emulator, not on real hardware.
- The Editor opens from the start menu, and double-clicking a file in Files opens it there.
- The emulator supports one vCPU with keyboard and mouse. Under QEMU the keyboard works but the
  PS/2 mouse delivers no packets, so the desktop there is keyboard-only.
- The terminal reports its new size to programs that query it. Automatic redraw in running
  programs that wait for `SIGWINCH` is not supported yet.
- Memory: the kernel image is about 6 MB. Download, extraction and index buffers are leased
  from the frame allocator only while a download or install needs them, and the package store
  grows in 8 MB chunks. With python3 and w3m installed the monitor shows about 54 MB in use.
  Programs still share one address space (see above).

The plan for the browser, store, plug and play, dual boot and mobile: `docs/designs/0005-roadmap.md`.
Details, evidence and the failures that shaped each step: `docs/case-study.md`,
`PROGRESS.md`, and the design and review documents under `docs/designs/`.

## License

Apache License 2.0. See `LICENSE`.
- `cat` takes several files; `cd` with no argument returns to `/`; `rm`/`cp`/`mv` handle directories with `-r`.
