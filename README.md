# TinyOS

A from-scratch x86_64 operating system and its own tiny Windows emulator, written in Rust and
a little assembly. It boots to a desktop, downloads real Alpine Linux packages, verifies them,
and runs the programs inside them. The OS itself (kernel, desktop and shell) is about 1 MB; the emulator adds 0.5 MB. Software
you install from the store lives on the disk image.

![TinyOS desktop: editor, files, software, monitor](docs/evidence/editor.png)

## Try it (Windows, no QEMU)

Requirements: Windows 10/11 with the "Windows Hypervisor Platform" feature enabled.

Run `release\run.cmd` with `kernel.efi`, `emu.exe` and `disk.img` next to it. On a fresh
checkout, build those files first (see Build). The checked-in `release/tinyos.zip` is an
older demo and does not include the interactive browser fixes.

`run.cmd` starts the Windows Hypervisor Platform emulator. A window opens with the TinyOS
desktop; click it and type.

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
HTML and CSS engine written from scratch in safe Rust (`tinyweb/`), not a port. It fetches pages
through the kernel (HTTPS through the emulator's TLS), applies external stylesheets, lays out blocks,
text, lists and tables, and handles the address bar (Ctrl+L), the wheel, Space and `b` to page, links
and Backspace for Back.

![Hacker News in tinyweb](docs/evidence/tinyweb-hn.png)

It has no JavaScript, floats, flexbox or images yet, so modern sites look wrong; static and
table-based pages look right. The engine is a separate crate with its own workspace and README, so
`tinyweb/` can be published as its own repository unchanged (`git subtree split -P tinyweb`).

## The Browser app: real websites in the emulator

Open **Browser** and the page you see is the real thing: the emulator runs the Chrome or Edge on your
PC in the background and shows its picture inside the TinyOS window. JavaScript, CSS, images,
forms and sign-ins all work; the pointer, wheel and keyboard are forwarded, and the address bar
follows links. Type an address, or words to search Google.

![Google search inside the TinyOS Browser](docs/evidence/browser-google-search.png)

This is a host-assisted view, like the host HTTPS offload: it exists only in the emulator, needs
Chrome or Edge installed on the PC, and keeps its cookies in `%LOCALAPPDATA%\TinyOS\web-profile`.
Without a host browser (or with `TINYOS_NO_WEBVIEW=1`) and on real hardware, the Browser falls back
to its own text renderer. `python scripts/web-test.py release/disk.img` checks it end to end.

Using it: click the page to type into it, click the address bar (or press Ctrl+L) to type an
address, then press Enter. The first visit may show Google's "Choose Chrome" box; click
"Do not use Chrome" once and the profile remembers it.

## A real browser engine inside TinyOS: NetSurf

The built-in Browser only shows text. For CSS, tables, images and real page layout, TinyOS runs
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
release/   tinyos.zip (kernel, emu.exe, disk image, launchers)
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
