# Drift report M7 — design vs implementation

Scope: `docs/designs/0001-tinyos-architecture.md` against the repository at the point of this
report. Milestones M0–M6 plus the work after them (network, packages, dynamic executables,
desktop, emulator boot, persistence, editor).

## Implemented and verified

| Design item | State | Evidence |
|---|---|---|
| UEFI PE kernel, `no_std` Rust + asm | done | boots under OVMF; 160 KB image |
| ExitBootServices with a fresh memory map | done | `boot services exited` |
| Frame allocator with self-test | done | 52k free frames, self-test passes |
| Page tables, NX by default, W^X for user code | done | `paging: enabled ... NX default`; huge-page splitting added |
| IDT + exceptions, APIC timer at 100 Hz | done | `int3 returned`, `timer: 100 Hz` |
| GDT/TSS, ring 3, syscall entry | done | shell runs in ring 3 |
| ELF64 loader | done | static and static-PIE, plus `PT_INTERP` |
| virtio-blk (legacy PCI) | done | block 0 `TINYOS` |
| virtio-net (modern PCI) + smoltcp | done | DHCP, DNS, HTTP 200 from the Alpine CDN |
| virtio-input keyboard (modern PCI) | done | `sendkey l s ret` runs `ls` |
| Package index, search | done | 5,964 packages |
| Package install with SHA-1 verify | done | busybox-static, nano + deps |
| Dependency resolution (`so:`) | done | musl, libncursesw pulled automatically |
| Framebuffer desktop with apps | done | 7 apps, mouse, dragging, taskbar |
| Own emulator booting the kernel | done | `emu --boot`, WHPX, no firmware |
| Persistent package store | done | survives reboot, 1 MB binaries included |
| Release image | done | 0.26 MB zip with kernel, emu, disk |

## Design items not implemented

| Design item | Reality | Consequence |
|---|---|---|
| Linux-compatible syscall table (broad) | ~45 calls implemented | many Linux programs fail at startup |
| Process table, fork/exec/wait, scheduler | none; one child at a time, synchronous | no pipelines, no background jobs, `sh` cannot run external commands |
| Per-process address spaces | one shared address space; children live in a fixed high range | no isolation between programs |
| Higher-half kernel | kernel runs at its load address | kernel and user share the low 4 GiB identity map |
| ext4 lower layer + overlay | ramfs + in-memory overlay with a custom log | no ext4, no mounting real filesystems |
| smoltcp on the emulator path | emulator uses host sockets instead | the emulator has no NIC |
| TLS + signed packages | plain HTTP, SHA-1 from the index only | a network attacker can substitute packages |
| A/B updates and rollback | not started | no OS update path |
| SMEP/SMAP, copyin/copyout | not enabled | kernel accesses user pointers directly |
| 96 MB desktop image with a browser | no image build; no browser | desktop is our own apps only |

## New drift introduced by the work after M6

- **Paravirtual doorbell** (`kernel/src/pv.rs`, port 0x600) is not in the design. It exists so the
  emulator can provide disk and sockets without implementing virtio-mmio. It is compiled in but only
  active when `BootInfo` says so; on QEMU it is inert.
- **The desktop** was specified as a compositor with per-app windows; it is a single-window manager
  with a fixed set of apps, no overlapping-app isolation, and no clipboard.
- **Persistence** is a custom append-only log, not the designed ext4 overlay. It stores whole files
  and rewrites the log on every change (O(size) per install).
- **The shell is a fixed binary at 0x400000**, not `/bin/sh` from a rootfs; the design assumed a
  rootfs with init.

## Risks

1. **No isolation.** A buggy program can corrupt the kernel or another program; the child range is
   fixed and shared.
2. **No authentication.** Packages are fetched over HTTP and verified only against an index fetched
   over the same channel.
3. **Memory.** The kernel image reserves ~57 MB of static buffers (download, index, scratch, store,
   replay, back buffer). It fits in 256 MB, but it is far from the "tiny" goal and it is what forced
   the kernel to load at 64 MiB in the emulator.
4. **Single child.** Running a program blocks the shell until it exits; a hung program hangs the
   shell (only a reset recovers).

## Next steps, in order

1. Per-process page tables (share the kernel half, private user half) — unblocks fork and isolation.
2. `fork`/`execve`/`wait4`/`pipe`/`dup2` so `sh` scripts and pipelines work.
3. TLS (rustls or a vendored TLS) and RSA signature verification of packages and the index.
4. Move the big static buffers to a frame-backed heap so the image shrinks and the shell can return
   to a low address.
5. A/B image slots and a rollback path.
