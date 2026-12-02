# Stage 8 — Intermediate Zoom Out Review

Target: `docs/designs/0001-tinyos-v2-architecture.md` (full file)
Lens: egm-zoom-out, auditing Comprehension and Critic additions
Inputs: `zoom_out_report.md`, `comprehension_report.md`, `critic_report.md`

## Re-check of the four earlier blockers

1. **musl ABI** — resolved on paper (Linux syscall numbers, 6-arg convention), but the
   scope is uncosted. A Linux syscall table is a multi-week workstream that the staging
   plan does not show. Not a false compromise, but an unpriced one.
2. **Execution model** — §3.7 is sufficient for M2 planning. The missing piece is the
   `syscall` entry stub and per-process address-space teardown, which belong in the
   detailed plan.
3. **Network stack** — §3.8 names smoltcp, DHCP, DNS, HTTP and rustls. The fallback
   (repo snapshot) is sensible, but it hides the fact that M3's acceptance test
   ("installs busybox from Alpine") requires the network path, not the snapshot.
4. **virtio transport** — the split is now explicit, but it doubles driver work. QEMU
   `microvm` with virtio-mmio would remove the split entirely. This is the strongest
   simplification available and should be decided before M1 driver work starts.

## New contradictions introduced by the fixes

### 🔴 Three escape hatches in core paths
The design now contains three "fallback" clauses: repo snapshot (M3), flat log-structured
FS (persistence), bundled OVMF (emulator). Each is a legitimate risk mitigation, but
together they let every hard milestone pass without the primary design working. Give each
fallback an explicit decision deadline and a cost, and state that the primary path is the
acceptance criterion.

### 🔴 The 96 MB desktop image is still impossible with a real browser
The Critic flagged the app budget; nothing in the design resolves it. Either name the
browser (and accept a larger image), or define the desktop image without a browser and
move browsing to `pkg install`. State the number for each app.

### 🟡 Emulator boot model is heavier than the goal
Implementing a UEFI shim in three backends is not "tiny". The direct-boot protocol
proposal from Stage 5 removes this. Decide now; it changes the kernel entry and the
emulator architecture.

## No false compromise detected in

* UEFI PE for QEMU/bare metal — justified by the QEMU PE loader limitation and the
  existing OVMF path.
* Stock musl instead of a custom libc — justified by effort and ecosystem compatibility.
* Software framebuffer — justified by the no-GPU non-goal.

## Verdict

The fixes resolved the original blockers but added three fallbacks and left two
contradictions (image budget, emulator boot model). The design is not ready for a
detailed implementation plan until those four decisions are made.
