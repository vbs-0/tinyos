# Stage 7 — Critic Review

Target: `docs/designs/0001-tinyos-v2-architecture.md` (FeatureRange 1..208)
Lenses: egm-design, egm-structural, egm-style
Standards: feature-spec-standard

## Design

### 🔴 No OS update or rollback path
§3.4 covers package install/remove, but nothing covers updating the kernel, init, or the
read-only lower layer. A device that cannot update its base image is a security liability.
Add an A/B slot or a signed image update path with rollback.

### 🔴 Security model lacks a threat model and privilege boundary
§5 states protections but not who the attacker is. `init` runs as root with no password
and the console autologins; any local process can signal PID 1. Define the trust boundary
(physical console vs network), the privilege drop for GUI apps, and what happens when the
console is the only auth factor.

### 🟡 HTTPS vs signature: pick one primary trust path
§3.8 adds rustls for TLS-only mirrors and §3.10 verifies RSA signatures. Both are costly.
Alpine mirrors serve HTTP; signatures are the real integrity control. Make HTTP plus
signature the default, and treat HTTPS as optional (feature-gated) to keep the base small.

### 🟡 ext4 write support is an unstated workstream
§3.9 needs copy-up, whiteouts and ext4 write support in the kernel. None of that appears in
the M1–M3 staging. Either schedule it or make the flat log-structured FS the primary upper
layer from the start and drop the ext4-write fallback.

## Structural

* §0 diagram contradicts §3.6 (virtio-mmio vs virtio-pci) and §3.4 (apk wording).
* §7 has no Status column; the M0 row embeds "(done 2026-12-02)" in the Acceptance cell.
* §6 references `make image` and `make test`, but the Makefile defines neither.
* Section numbering: §3.7–§3.10 were appended after §3.6; §4 budgets and §7 staging do not
  reference them, so the staging plan does not cover the execution model, network stack,
  overlay or crypto work.
* No `## Detailed Implementation Plan`, despite the document title.

## Style

* Undefined jargon on first use (see Stage 6). Define `PML4`, `GOP`, `copy-up`, `whiteout`,
  `W^X` in a short glossary.
* "from scratch" is used three times with different meanings; define it once.
* Inconsistent naming: "TinyOS v2", "v2", "the OS".
* Passive constructions hide ownership ("is verified", "is started"); name the component.

## Verdict

Two design-level gaps (update path, threat model) and two structural gaps (no detailed
plan, stale diagram) block readiness. The rest is editable.
