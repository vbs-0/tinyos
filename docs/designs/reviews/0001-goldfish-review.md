# Goldfish Review Report

**Target:** `docs/designs/0001-tinyos-v2-architecture.md` (`L1-151`)

## Reviewer Status

| Reviewer | Status |
| --- | --- |
| `egm-design` | completed |
| `egm-codebase-details` | completed |
| `egm-zoom-out` | completed |
| `egm-comprehension` | completed |
| `egm-implementation-readiness` | completed |
| `egm-structural` | completed |
| `egm-inventive-catalyst` | completed |

*Note: no subagent harness was available in this session; per the workspace
autonomous-fallback rule, all seven lenses were executed in the primary thread
against the document and the live `kernel/`, `emu/`, `userland/`, `pkg/`,
`Makefile`, `scripts/run-ovmf.ps1`, `README.md`, `PROGRESS.md`, and
`docs/designs/0002-drift-report-m0.md` sources.*

## Prioritized Findings (Blockers -> Major -> Nits)

### musl userland contradicts "no Linux syscall compatibility" - Severity: Blocker
* **Reviewer Lens:** `egm-design`, `egm-zoom-out`
* **Affected Scope:** `L46-48` (non-goals), `L67-71` (syscall ABI), `L74-80` (musl userland)
* **Discrepancy Description**: §3.3 specifies "static musl binaries" while §2
  non-goals reject Linux syscall/binary compatibility and §3.2 defines a custom
  ABI (`rax` = number, `rdi/rsi/rdx` = args). Stock musl issues Linux syscall
  numbers through `syscall` with the Linux 6-argument convention (`rdi, rsi,
  rdx, r10, r8, r9`). Unmodified musl binaries cannot run on this ABI.
* **Rationale & Recommendation**: The doc must pick one: (a) port musl to the
  custom syscall layer (document the `syscall_arch` fork as an explicit
  workstream), (b) implement the Linux syscall table (re-opening the rejected
  non-goal), or (c) drop musl for a custom libc. This decision gates M2 and
  reshapes §3.2 and §3.3.

### No process/execution model specified - Severity: Blocker
* **Reviewer Lens:** `egm-implementation-readiness`, `egm-design`
* **Affected Scope:** `L14-17` (exec /sbin/init in diagram), `L65-71` (kernel
  modules), `L133-143` (staging)
* **Discrepancy Description**: The flow diagram jumps from `virtio-mmio probe`
  to `exec /sbin/init`, but no section defines ring-3 entry, per-process page
  tables, an ELF loader, context switching, or a scheduler. `kernel/src` has no
  tasking code and the module list in §3.2 omits `process`/`sched`/`elf`.
* **Rationale & Recommendation**: Add a §3.x "Execution Model" covering user
  address-space layout, ELF64 loading, `iretq`/syscall entry path, and the
  scheduling policy. M2's acceptance ("shell runs ls/cat/ps") is unreachable
  without it.

### No network stack specified; pkg depends on it - Severity: Blocker
* **Reviewer Lens:** `egm-zoom-out`, `egm-implementation-readiness`
* **Affected Scope:** `L18` (init: "net"), `L83-87` (pkg fetches APKINDEX from a
  mirror), `L96-103` (emulator virtio devices)
* **Discrepancy Description**: `init` "starts the network" and `pkg` downloads
  `APKINDEX.tar.gz` over HTTP(S), yet the doc names no TCP/IP stack, no
  virtio-net driver detail beyond "transport shared by all backends", and no
  TLS story for mirror signature verification transport.
* **Rationale & Recommendation**: Writing a TCP/IP stack is a project-scale
  task. Specify smoltcp (or equivalent) integration as an explicit component
  and milestone, or downgrade pkg to install from a local/repo snapshot on the
  data disk for M3.

### virtio-mmio assumed on QEMU x86; PCI absent from the design - Severity: Blocker
* **Reviewer Lens:** `egm-codebase-details`, `egm-structural`
* **Affected Scope:** `L15` (diagram), `L98-99` (emulator transport)
* **Discrepancy Description**: §0/§3.2/§3.6 standardize on virtio-mmio as the
  single transport, but the QEMU target is `q35` (see `scripts/run-ovmf.ps1`),
  where devices enumerate over PCI. virtio-mmio on x86 QEMU is a niche
  `-device` path with reduced feature support. The doc never mentions PCI/PCIe
  enumeration at all.
* **Rationale & Recommendation**: Either scope the kernel to virtio-pci for
  QEMU/bare metal and keep virtio-mmio only inside `emu/` (state the split
  explicitly), or justify virtio-mmio-on-x86 and document the required QEMU
  invocation. As written, "same image runs on QEMU and the own emulator" is
  not implementable with one transport.

### Workspace membership drifts from §6 - Severity: Major
* **Reviewer Lens:** `egm-codebase-details`
* **Affected Scope:** `L126` ("Cargo workspace: kernel, emu, pkg, userland, gui")
* **Discrepancy Description**: Root `Cargo.toml` declares `members = ["kernel",
  "emu"]`. `userland/src/` and `pkg/src/` are empty directories; `gui/` does
  not exist.
* **Rationale & Recommendation**: Acceptable at M0, but the doc should either
  mark `pkg`/`userland`/`gui` as "planned crates" or the workspace should add
  stub members so `cargo build` exercises them from M1 on.

### Syscall ABI has too few argument registers - Severity: Major
* **Reviewer Lens:** `egm-design`, `egm-implementation-readiness`
* **Affected Scope:** `L71`
* **Discrepancy Description**: `rdi/rsi/rdx` gives three arguments. Even a
  minimal POSIX-ish surface (`read`, `write`, `openat`, `mmap`) routinely
  needs 4-6; musl's `syscall_arch` uses `r10/r8/r9` for args 4-6.
* **Rationale & Recommendation**: Specify the full register convention
  (`rdi, rsi, rdx, r10, r8, r9`) and the clobber list (`rcx`, `r11`) now;
  changing the ABI after userland exists is expensive.

### Emulator UEFI shim is massively under-specified - Severity: Major
* **Reviewer Lens:** `egm-implementation-readiness`, `egm-zoom-out`
* **Affected Scope:** `L96-103`
* **Discrepancy Description**: "Loads the UEFI PE with a minimal UEFI shim"
  glosses over implementing an `EFI_SYSTEM_TABLE`, boot-services function
  table, memory-map handoff, GOP protocol, and `ExitBootServices` semantics
  inside the emulator — in three hypervisor backends. No interface spec exists.
* **Rationale & Recommendation**: Either enumerate the exact boot-services
  subset the shim must implement (GetMemoryMap, AllocatePool, LocateProtocol
  for GOP, ExitBootServices, Exit) with a per-backend matrix, or reconsider a
  simpler emulator-only boot protocol to halve M5 scope.

### Overlay filesystem undefined - Severity: Major
* **Reviewer Lens:** `egm-structural`, `egm-design`
* **Affected Scope:** `L16` (diagram "overlay upper"), `L84-87` (pkg installs
  into overlay), `L148-149` (ext4 fallback risk)
* **Discrepancy Description**: The writable "overlay" is referenced as a
  component but has no specification: upper FS type, layering semantics
  (whiteouts? copy-up?), where it lives (second disk? partition?), or its
  interplay with the "custom FS" fallback in §8.
* **Rationale & Recommendation**: Add an "Overlay / persistence" subsection
  defining upper FS, mount layout, and rollback mechanics for pkg; the
  rollback invariant in §3.4 cannot be designed without it.

### Package signature verification lacks a crypto plan - Severity: Major
* **Reviewer Lens:** `egm-implementation-readiness`, `egm-codebase-details`
* **Affected Scope:** `L84-85`, `L119-121`
* **Discrepancy Description**: "verifies RSA signatures" requires RSA + SHA
  implementations; `kernel`/`emu` have zero dependencies and no crypto crate
  or vendored implementation is named. Alpine APK v2 signatures also need
  specific key formats.
* **Rationale & Recommendation**: Name the crypto implementation (e.g.,
  `rsa`/`sha2` crates or a vendored minimal RSA), state which Alpine key
  format is supported, and how the trusted keyring ships in the read-only
  lower layer.

### Security model lacks enforcement mechanics - Severity: Major
* **Reviewer Lens:** `egm-design`
* **Affected Scope:** `L117-123`
* **Discrepancy Description**: "Syscalls validate user pointers; no kernel
  execution of user pages" presumes SMEP/SMAP (or equivalent page-table
  protections), NX, and a copyin/copyout boundary — none of which appear in
  the kernel module list or the memory-init plan.
* **Rationale & Recommendation**: State the CPU features enabled (SMEP, SMAP,
  NXE), the user-kernel copy boundary API, and where pointer validation lives
  in the syscall path.

### Serial TX loop violates the 1 ms busy-loop invariant - Severity: Nit
* **Reviewer Lens:** `egm-codebase-details`
* **Affected Scope:** `L69-70`; `kernel/src/serial.rs:29-33`
* **Discrepancy Description**: `wait_tx()` polls LSR with no bound, while §3.2
  bans busy loops > 1 ms outside `hlt`. A stalled UART hangs boot silently.
* **Rationale & Recommendation**: Exempt serial in the invariant text or add a
  bounded retry; also note COM1 may not exist on all bare-metal targets.

### RAM/boot budgets measured by tools that do not exist yet - Severity: Nit
* **Reviewer Lens:** `egm-implementation-readiness`
* **Affected Scope:** `L105-115`
* **Discrepancy Description**: "Idle RAM" and "4 apps RAM" are measured by a
  `monitor` app that only ships at M4; "boot to GUI < 3 s" needs a
  first-frame timestamp the compositor spec does not mention emitting.
* **Rationale & Recommendation**: Specify measurement instrumentation (serial
  boot timestamps, a kernel memory counter readable before M4) so budgets are
  verifiable at each stage.

### Diagram/wording drift vs. build reality - Severity: Nit
* **Reviewer Lens:** `egm-codebase-details`, `egm-comprehension`, `egm-structural`
* **Affected Scope:** `L10-26`, `L137`, plus `README.md` / `scripts/run-ovmf.ps1`
* **Discrepancy Description**: (a) §0 diagram shows a single QEMU/emu source
  and omits the separate disk/ESP artifacts. (b) README still says
  `rustup target add x86_64-unknown-none` while the kernel builds for
  `x86_64-unknown-uefi`. (c) `run-ovmf.ps1` pairs `edk2-x86_64-code.fd` with
  `edk2-i386-vars.fd`. (d) M0 row embeds "(done 2026-12-02)" inside the
  Acceptance column rather than a Status column. (e) §0 says "installs apk"
  which reads as apk-tools; §1 clarifies it is the apk v2 *format* — align
  wording.
* **Rationale & Recommendation**: Small edits: fix README target name, split a
  Status column into the staging table, label the apk *format* in the diagram,
  and correct or justify the vars-fd pairing.
