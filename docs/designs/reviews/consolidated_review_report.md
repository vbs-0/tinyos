# Consolidated Review Report

Target: `docs/designs/0001-tinyos-v2-architecture.md`
Pipeline: Stages 5 → 6 → 7 → 8 → 9 (uninterrupted)
Reports: `zoom_out_report.md`, `comprehension_report.md`, `critic_report.md`,
`intermediate_zoom_out_report.md`, `implementation_readiness_report.md`

## Blockers

| # | Finding | Source stage |
|---|---|---|
| B1 | No detailed implementation plan; milestones are deliverables, not tasks | 6, 7, 9 |
| B2 | 96 MB desktop image contradicts a real browser/GUI app set; no per-app budget | 5, 7, 8 |
| B3 | Own emulator must implement a UEFI shim in three backends — not "tiny"; direct-boot protocol needed | 5, 8 |
| B4 | No OS update/rollback path for kernel, init or lower layer | 7 |
| B5 | Security model has no threat model or privilege boundary (root init, console autologin) | 7 |
| B6 | Three fallbacks (repo snapshot, flat FS, bundled OVMF) let every hard milestone pass without the primary path | 8 |
| B7 | Codebase drift: 10 designed kernel modules, 2 exist; emulator is a classifier; pkg/userland/gui empty | 9 |

## Majors

| # | Finding | Source stage |
|---|---|---|
| M1 | Linux syscall subset is unbounded and uncosted; no table, no test binary | 5, 8 |
| M2 | virtio-pci + virtio-mmio split doubles driver work; QEMU `microvm` removes it | 5, 8 |
| M3 | HTTPS/rustls vs HTTP+signature not decided; both are expensive | 7 |
| M4 | ext4 write/copy-up/whiteout is an unstated workstream not in M1–M3 | 7 |
| M5 | No test strategy; M1 acceptance has no defined data-disk format | 9 |
| M6 | `make image` / `make test` referenced but not defined | 7, 9 |
| M7 | Emulator backend/device matrix unspecified | 9 |
| M8 | Package client algorithms underspecified (APKINDEX, key selection, conflicts, transaction) | 9 |
| M9 | "From scratch" boundary undefined (musl, smoltcp, rustls, sha2, rsa) | 5 |
| M10 | Undefined jargon on first use; no glossary | 6, 7 |

## Nits

| # | Finding |
|---|---|
| N1 | §0 diagram stale (virtio-mmio, "installs apk", missing ESP/data disk) |
| N2 | §7 has no Status column; M0 status inside Acceptance cell |
| N3 | Naming inconsistency ("TinyOS v2", "v2", "the OS") |
| N4 | Passive constructions hide component ownership |
| N5 | Budgets measured by a `monitor` app that ships at M4 |

## Traceability Matrix

| Finding | Action | Target artifact |
|---|---|---|
| B1 | Write `## Detailed Implementation Plan` for M1 with file-level tasks and acceptance commands | design doc §9 |
| B2 | Add per-app size budget; decide browser policy (bundle vs `pkg install`) | design doc §2, §3.5 |
| B3 | Adopt direct-boot protocol for `emu`; keep UEFI for QEMU/bare metal | design doc §3.1, §3.6 |
| B4 | Add A/B image slots + signed update with rollback | design doc §3.11 |
| B5 | Add threat model and privilege drop for GUI apps | design doc §5 |
| B6 | Give each fallback a decision deadline and cost; primary path is the acceptance | design doc §8 |
| B7 | Track module implementation in PROGRESS; do not claim modules as existing | PROGRESS.md |
| M1 | Define first 40 syscalls + conformance test binary | design doc §3.2 |
| M2 | Evaluate QEMU `microvm`; if accepted, drop virtio-pci from M1 | design doc §3.6 |
| M3 | Make HTTP+signature primary; feature-gate TLS | design doc §3.8 |
| M4 | Schedule ext4 write work or make flat FS primary | design doc §3.9, §7 |
| M5 | Add test strategy and data-disk format | design doc §7, §9 |
| M6 | Define `make image` and `make test` | Makefile |
| M7 | Write backend/device matrix | design doc §3.6 |
| M8 | Specify pkg algorithms and transaction boundary | design doc §3.4 |
| M9 | State the from-scratch boundary | design doc §1 |
| M10 | Add glossary | design doc §0.1 |

## Verdict

The design is a credible component contract but not implementation-ready. B1–B3 must be
resolved before M1 driver work: a detailed M1 plan, an app/image budget, and the emulator
boot model. B4–B6 are design gaps to close before M5.
