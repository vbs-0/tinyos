?# TinyOS — Working State

Updated: 2026-12-02

## Current Stage

**M0 complete; M1 planned in detail, implementation starting.**

* M0: from-scratch Rust UEFI kernel boots under OVMF/QEMU, prints to COM1 (2048 bytes).
* M1a: UEFI boot services reached; memory map read:
  `memory map: 98 entries, 12803 MiB`, `map key: 0x473`, `descriptor size: 48`.
* **M1 task 1 done:** `ExitBootServices: 0x0` → `boot services exited`. The kernel now owns
  the machine; no firmware services are used after this point.
* **M1 task 2 done:** bitmap frame allocator over the memory map.
  `frames free: 52656 (205 MiB)`; self-test `allocated 1000 frames, distinct=yes`,
  counters `52656/51656/52656`.
* **M1 task 3 done (identity W^X):** own page tables, 4 GiB identity map with 2 MiB pages,
  NX by default, kernel region executable. `paging: enabled, cr3=0xde23000`. Higher-half
  relocation deferred to M2 (needs a relink for the small code model).
* **M1 task 4 done:** IDT with 256 vectors and 32 exception stubs. `int3` round-trip:
  `exception 3 err=0 rip=0xddf8c4b` → `int3 returned`.
* **M1 task 5 done:** local APIC enabled and calibrated against PIT channel 2.
  `apic: 62695120 ticks/s, initial=626951`, 100 Hz on vector 32, ticks at 1 s intervals.
* **M1 task 6 done (framebuffer):** GOP captured before exit (`1280x800, stride=1280,
  format=1, base=0x80000000`), framebuffer owned after paging, color-bar test pattern
  verified on screen. Text rendering needs a font asset; deferred to the GUI milestone.
* **M1 task 7 done (M1 acceptance):** legacy virtio-pci block driver reads block 0.
  `virtio-blk: block 0: 0x54 0x49 0x4e 0x59 0x4f 0x53` / `ascii: TINYOS`.
  QEMU target is q35 + `virtio-blk-pci,disable-modern=on` (microvm cannot boot the UEFI PE).
* **M1 task 8 done:** `make run-disk` builds, boots and reads block 0 end to end.
* **M1 complete.** Next: M2 (init, shell, static coreutils, Linux syscall subset).
* M1 plan: design doc §9 (8 tasks with files and acceptance).

## EGM Pipeline

| Step | Status |
|---|---|
| egm-brainstorm (concepts_brief.md) | done |
| egm-draft (docs/designs/0001) | done |
| egm-drift-report (0002) | done for M0 |
| egm-review (5 stages + consolidated) | done — `docs/designs/reviews/` |
| egm-resolve | applied inline: B2, B3, B4, B5, M2 fixed in the design |
| egm-lite / egm-review-loop | next after M1 |

## Review Reports

* `reviews/zoom_out_report.md` (Stage 5)
* `reviews/comprehension_report.md` (Stage 6)
* `reviews/critic_report.md` (Stage 7)
* `reviews/intermediate_zoom_out_report.md` (Stage 8)
* `reviews/implementation_readiness_report.md` (Stage 9)
* `reviews/consolidated_review_report.md` (prioritized + traceability)

## Design Changes After Review

* §2: per-app size budget; no bundled browser; Firefox via `pkg install`.
* §3.6: `emu/` uses a direct-boot protocol; QEMU uses `-M microvm` + virtio-mmio; PCI is
  a later compatibility target.
* §3.11: A/B image slots, signed updates, rollback invariant.
* §5: threat model and privilege boundary.
* §9: detailed M1 plan (8 tasks, files, acceptance, test commands).

## Next Actions (M1)

1. ~~Task 1: `ExitBootServices` after capturing the memory map.~~ done
2. ~~Task 2: frame allocator from the memory descriptors.~~ done
3. ~~Task 3: higher-half page tables, W^X (identity-mapped W^X done; higher-half deferred).~~
4. ~~Task 4: IDT + exception handlers.~~ done
5. ~~Task 5: APIC timer at 100 Hz.~~ done
6. ~~Task 6: console abstraction (serial + GOP).~~ framebuffer done; text font deferred.
7. ~~Task 7: virtio-mmio probe + virtio-blk, read block 0.~~ done via legacy virtio-pci.
8. ~~Task 8: `make run-disk` target.~~ done

## M2 Next

1. ~~GDT + TSS (kernel/user segments, RSP0).~~ done: `gdt: loaded, tss rsp0=0xddee060`.
2. ~~Syscall table (Linux numbers) + `syscall` entry stub + ring-3 test.~~ done:
   `hello from ring 3` / `ring3: exit syscall`.
3. ~~ELF64 loader + per-process page tables (replaces the temporary user-bit region).~~
   done: ELF from disk mapped with 4 KiB user pages, own stack, ring-3 entry.
   `user elf: hello from 0x400000`.
4. ~~`init` as PID 1, `sh`, coreutils subset.~~ interactive shell done:
   prompt, read/write/exit syscalls, register-preserving syscall ABI.
   Next: VFS + process table so `ls`, `cat`, `ps` can exist.
5. Test: shell runs `ls`, `cat`, `ps` on the real kernel.

## Verified Commands

```
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
cargo build -p kernel --release --target x86_64-unknown-uefi
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/run-ovmf.ps1
cargo +stable-x86_64-pc-windows-gnu build -p emu --release
```

