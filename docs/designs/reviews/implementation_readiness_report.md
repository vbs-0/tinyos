# Stage 9 — Implementation Readiness Test

Target: `docs/designs/0001-tinyos-v2-architecture.md` (DetailedRange = full document; no
detailed plan exists)
Lenses: egm-implementation-readiness, egm-codebase-details, egm-style
Standard: implementation-readiness-standard

## Blockers

### 🔴 No detailed implementation plan
The document has no `## Detailed Implementation Plan` section. Milestones name
deliverables, not tasks. An implementer cannot start M1 from this document without making
design decisions the document should already contain: page-table layout, allocator
algorithm, IDT vector assignment, virtio queue size, data-disk format, and the syscall
table contents.

Required additions:

* Work breakdown per milestone with file paths and function names.
* Per-task acceptance commands and expected output.
* The first syscall table (numbers and signatures).
* The data-disk layout (partition table, filesystem, label, size).
* The emulator device list per backend and the MMIO address map.

### 🔴 Codebase drift from the design
`kernel/src` contains only `main.rs`, `serial.rs`, `uefi.rs`. The design claims `memory`,
`interrupts`, `timer`, `process`, `sched`, `elf`, `virtio`, `net`, `fs`, `overlay` and
`syscall` modules. `emu/src/main.rs` is a PE/ELF classifier, not a virtual machine.
`pkg`, `userland` and `gui` are empty library stubs. The gap is expected at M0, but the
document presents the components as designed, not planned.

## Majors

### 🟡 No test strategy
No unit tests, no integration harness, no emulator boot matrix, no syscall conformance
tests. M1's acceptance ("reads block 0 from the data disk") has no defined data-disk
format, so it cannot be automated.

### 🟡 `make image` and `make test` are referenced but undefined
§6 lists both targets; the Makefile defines `kernel`, `emu`, `check`, `run`, `clean`.

### 🟡 Emulator backend matrix is unspecified
No statement of which virtio devices each backend exposes, no MMIO base addresses, no
interrupt routing. WHPX, KVM and HVF have different capabilities; the matrix is required
before M5.

### 🟡 Package client inputs are underspecified
APKINDEX parsing, signature key selection, dependency conflict resolution and the install
transaction boundary are named but not defined. "Topological sort" is the only algorithm.

## Nits

* §7 has no Status column; M0 status is embedded in the Acceptance cell.
* §0 diagram is stale (virtio-mmio, "installs apk", no ESP/data disk).
* `make run` works; README and design now agree on the UEFI target.
* `edk2-x86_64-code.fd` + `edk2-i386-vars.fd` pairing is correct and documented.

## Verdict

Not implementation-ready. The design is a component contract, not a plan. The next
artifact must be a detailed implementation plan for M1 only (page tables, allocator, IDT,
timer, virtio-mmio, serial console), with tasks small enough to verify individually.
