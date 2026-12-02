# Drift Report — M0 (2026-12-02)

Compares `docs/designs/0001-tinyos-v2-architecture.md` against the code now in the tree.

## Drift found

| Design said | Code/ reality | Action |
|---|---|---|
| Boot via multiboot2 ELF | Kernel is a UEFI PE (`x86_64-unknown-uefi`), booted through OVMF | Design updated: UEFI PE is the boot protocol |
| `kernel/src/arch/x86_64/boot.s` exists | No boot asm; UEFI firmware handles the transition | Design §3.1 rewritten |
| QEMU `-kernel kernel.elf` | QEMU rejects a bare PE (`invalid kernel header`); OVMF + ESP works | README/Makefile use the OVMF command |
| Emulator loads multiboot2 ELF | Emulator only classifies PE/ELF (`--check`) | Design §3.6 updated; WHPX backend still M5 |
| Build with MSVC default toolchain | MSVC `link.exe` is absent; GNU toolchain is used for host binaries | Design §6 updated; Makefile must use `+stable-x86_64-pc-windows-gnu` for `emu` |
| Kernel < 2 MB | `kernel.efi` is 2048 bytes | Within budget; keep |

## Verified

* `cargo build -p kernel --release --target x86_64-unknown-uefi` succeeds.
* OVMF boot prints `TinyOS v2 kernel (UEFI)` / `boot ok` on COM1.
* `cargo +stable-x86_64-pc-windows-gnu run -p emu -- --check <kernel.efi>` reports
  `PE/COFF EFI application`, entry `0x1000`, 2048 bytes.

## Open items

1. Makefile still references the old `-kernel` run path; switch to OVMF.
2. `emu` prints "loadable by QEMU -kernel" — wording is wrong; change to UEFI/OVMF.
3. No memory map, IDT, timer or drivers yet (M1).
4. No `userland/`, `pkg/`, `gui/` crates yet despite being in the design.
