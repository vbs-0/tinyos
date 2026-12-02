# Drift Report — M2 to M6 (2026-12-02)

Compares `docs/designs/0001-tinyos-architecture.md` with the code and the verified build.

## Drift found

| Design said | Code / reality | Action |
|---|---|---|
| Static musl binaries in `userland/` | One custom `no_std` Rust user ELF (`user/`), Linux-numbered syscalls, no libc | Design updated later; musl compatibility remains the goal for `pkg` payloads |
| `init` as PID 1, process table | The shell is the only user process; `ps` returns a static table | Process table and `init` are pending |
| Per-process page tables | One kernel address space with per-page user mappings | Per-process PML4 pending |
| Higher-half kernel | Identity-mapped kernel, higher half deferred (small code model) | Relink required; recorded in M2 |
| virtio-mmio via QEMU microvm | q35 + OVMF + **legacy virtio-pci**; microvm cannot boot the UEFI PE | Design updated in §3.6 |
| Network stack (smoltcp) for M3 | Local package repo only; no virtio-net driver | Network stack pending |
| apk v2 packages from Alpine | Local static repo (`hello`, `motd2`), overlay install/remove | Network + signature path pending |
| GUI with four interactive apps | Display-only panels + console mirror; no input device | virtio-input keyboard pending |
| Emulator boots the TinyOS kernel | WHPX partition + a 16-bit test guest; no kernel boot path | Direct-boot loader or UEFI shim pending |
| Desktop image < 96 MB | `release/tinyos.zip` is 17 KB because no apps are bundled | Desktop image pending |

## Verified rather than assumed

* Frame allocator self-test, page tables with NX, IDT, APIC timer, GOP, virtio-blk,
  ELF loader, ring-3 shell, package install/remove, GUI render, WHPX partition and guest.
* `make test` asserts all ten boot milestones plus the WHPX probe on every run.

## Open items in priority order

1. Keyboard input (virtio-input) so the GUI shell is usable without serial.
2. Emulator: virtio-mmio devices and a direct-boot loader for the kernel.
3. Network stack (virtio-net + smoltcp) and a real Alpine mirror for `pkg`.
4. `init` + process table + per-process address spaces.
5. Higher-half relocation and the desktop image with bundled apps.
