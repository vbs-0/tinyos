# tinyweb intelligent architecture

* **Author:** vbs-0
* **Date:** 2026-06-16
* **Review note:** the multi-lens Goldfish review could not run as fresh-context subagents (the harness returned "no API providers available" for every spawn attempt). The analysis below applies the same seven lenses in the primary thread instead. That is weaker than a true Goldfish review — one mind holds the whole context and can talk itself into consistency — and it is labeled here so nobody mistakes it for the real thing.

## Overview

tinyweb is a browser engine written from scratch in safe Rust, about 4,000 lines today plus image decoders, living in `tinyweb/` as a standalone publishable crate. It already parses HTML and CSS, lays out block/inline/table content, renders proportional TrueType text, decodes PNG/GIF/JPEG, and draws real pages inside TinyOS.

The goal: grow it into an engine that renders modern websites — in the class of Servo, Ladybird, Ultralight and WPE WebKit, not a Chromium shell — while staying an order of magnitude smaller and lighter than all of them. The owner's thesis is that this is possible because existing engines accreted features over decades, while tinyweb can design the hard parts (tabs, memory, rendering, JavaScript) as one system from the start.

The proposed architecture collapses the feature list into three shared mechanisms plus two supporting ones:

1. **One priority task scheduler** for all work (parse, style, layout, raster, decode, timers, JS). Background-tab freezing is priority zero, not a feature. Adaptive thread allocation is a property of the scheduler's executor, not of the work items. Cancellation kills obsolete work instantly.
2. **One memory governor**: every cache registers `size() / shrink_to(budget) / cost_to_rebuild()`. Budgets rebalance across caches weighted by hit rate times rebuild cost, driven by real machine memory pressure. No fixed cache-size constants.
3. **One immutable content-hashed tile store**: display lists rasterize into tiles keyed by content hash. Scrolling is a blit. Dirty regions are tiles whose hash changed. The GPU seam is exactly one type (`TileRef = Cpu | Gpu`); hardware video decode is a tile producer behind the same seam.
4. **Demand-driven incremental layout**: layout as memoized pure functions keyed by content version and inputs, so invalidation is correct by construction.
5. **String interning and zero-copy text atoms**, so hashing and comparing display items is cheap — which is what makes mechanism 3 affordable.

Hard requirements: modern-site compatibility AND minimal size. Both. The design must reconcile them rather than trade one off.

## Analysis

### What is wrong with the concept first (critique-first standard)

**1. The central contradiction is real and unresolved.** JavaScript alone roughly doubles an engine's size and complexity; layout for the modern web (flexbox, grid, floats, positioning) is most of what makes Ladybird millions of lines. "Render everything Chrome renders" and "10x smaller than Servo" pull in opposite directions. The concept asserts they can be reconciled through architecture, but architecture does not repeal the spec: a correct flexbox implementation is large no matter how cleverly it is factored. The honest version of the goal is: small *mechanisms*, large *spec surface*, and the size advantage must come from the mechanisms, from no legacy compatibility burden, and from reusing small proven libraries — not from the layout code being magically compact.

**2. The content-hash tile store can defeat itself.** Hashing every display item every frame is O(page size) — on a long page that can cost as much as the rasterization it avoids. The design only works if hashing is itself incremental (hashes computed once at display-list build time and stored, not recomputed per frame). Cross-tab tile sharing is weaker than it sounds: real pages almost never share pixel-identical 256×256 tiles except whitespace and chrome. The mechanism's real wins are scroll-as-blit and damage tracking, not dedup.

**3. The memory governor is a control loop, and control loops oscillate.** Weighted eviction by rebuild cost can thrash under pressure: evict the JPEG, need it next frame, re-fetch for 60 ms, evict again. It needs damping — minimum residence time, hysteresis on budget changes — or the intelligence performs worse than a fixed-size LRU. Nobody has budgeted the work to tune this.

**4. Cancellation is not free.** "Every queued task dies instantly" ignores that layout and script are not safely cancellable at arbitrary points. Cooperative cancellation needs explicit yield points, and naive cancellation during typing causes redraw storms — the exact pathology Chromium's scheduler literature warns about.

**5. The threading story is partly fiction.** Caches behind `RefCell`, text atoms tied to DOM arenas — the engine core is single-threaded *by structure*, not by policy. When kernel threads arrive, parts of the core need redesign, not just a new executor. Claiming otherwise stores up a surprise.

**6. QuickJS contradicts the security model.** The engine is `forbid(unsafe_code)`; QuickJS is C. Either the engine accepts an unsafe FFI boundary at its most security-critical surface, or JS runs in a separate process — which requires kernel process isolation that does not exist yet. This is the single largest unresolved fork in the whole plan. Alternatives: Boa or a self-written Rust JS engine (safe but slower and years of work), or accepting the boundary with extreme care and fuzzing.

**7. No correctness-verification strategy.** Modern-site compatibility converges only through systematic comparison against reference browsers on real sites. Nothing in the concept covers test infrastructure — reference screenshots, layout dump comparison, the WPT suite. An engine without this accumulates plausible-looking wrongness.

### Lens findings (same-context review)

**Contrarian/YAGNI:** Do not build the scheduler, governor and tile store as frameworks before the features that need them. Build dirty-region scrolling for the one scrolling path that exists; extract the tile store when a second consumer appears. The scheduler as a cooperative executor is justified now (text-first-image-second loading already hand-rolls it); the governor is justified only once there are at least two real caches under pressure (there are: glyphs, images). Skip: cross-tab dedup (no tabs exist yet), adaptive threads (no threads exist), GPU seam implementation (keep the *type* seam only).

**Cost/economics:** Memory ceiling matters more than CPU on the target machines. Per-glyph cache cloning bitmaps on every frame is a measurable waste introduced in the font work — fine now, flagged. Decode-then-raster of large images (8+ MP) will dominate memory; the governor must cap decoded-image residency, not just count it.

**UX/ergonomics:** Freezing needs a user-visible control (per-tab or global) or it is invisible machinery. The API seam for embedders (Resources trait) is already good; keep the scheduler behind it rather than exposing it.

**Migration/compatibility:** The display list is the engine's central data structure; the tile store changes it fundamentally. Do it before more paint/layout features land, or every later feature pays a migration tax. Bitmap-font fallback must stay (tests depend on it).

**Observability/debuggability:** A small engine's advantage is comprehensibility — keep it that way: the scheduler must have a built-in task trace, the governor a one-line stats dump, layout a text dump mode. These cost little now and are painful to retrofit. This is also the correctness-verification hook: layout dumps are the diffable artifact for reference testing.

**Long-term tech debt:** The demand-driven layout memoization is the riskiest bet: implicit inputs (fonts, viewport, aspect ratios) make cache keys subtle, and wrong invalidation produces bugs that look like random misrendering. The simpler version — version stamps up the ancestor chain with full re-layout of dirty subtrees — captures most of the win at a fraction of the cleverness. Prefer it until profiling says otherwise.

**Inventive catalyst:** The contradiction "more compatibility vs less weight" resolves the same way the industry already proved once: the engine's *shell* (UI, networking policy, caching, tab lifecycle) is where lightness lives, because Chrome-class engines spend most of their weight there, not in layout. tinyweb's bet should be stated as: minimal shell, full spec surface, over time. The tile store's deep win is not dedup — it is that immutability makes the whole render pipeline trivially correct under concurrency later, which is the same property that makes it free to cache. One mechanism, three payoffs: that is the right kind of invention. Ideal final result framing: the tile store should eventually feel like it isn't there — paint produces hashes as a byproduct, scrolling never asks paint anything.

### What the concept gets right (and should keep)

- Collapsing nine features into few shared mechanisms is the correct instinct and is what makes the lightness goal plausible at all.
- Freezing-as-priority-zero is genuinely better than Chrome's bolted-on freezing.
- Keeping the GPU/hardware-video seam as a type, not an implementation, matches TinyOS reality.
- Text-first-image-second loading already works and already shows the scheduler's shape.
- No legacy burden is a real advantage: no quirks mode, no XHTML, no deprecated anything.

## Goals vs. Non-Goals

**In-scope goals:**
- Render modern real websites (news, documentation, Wikipedia, GitHub, search engines) readably and correctly.
- Stay an order of magnitude lighter than Servo/Ladybird-class engines in binary size and idle memory.
- Scheduler skeleton (cooperative), memory governor, tile store with dirty-region scrolling, version-stamp incremental layout, string interning, zero-copy atoms.
- JavaScript path resolved (engine choice + security story) as a designed seam, even if implementation comes later.
- Correctness infrastructure: layout/text dump comparison and reference screenshot testing as a first-class citizen.
- Tab freezing with user control once tabs exist.

**Out-of-scope non-goals:**
- Video/audio decode implementation (seam only).
- GPU backend implementation (type seam only).
- Multi-threaded execution (single-thread cooperative executor now; design must not preclude it).
- WebGL/WebGPU/WebRTC/WebAssembly — not on the horizon.
- Full WPT pass rates or pixel-perfect parity with Chromium — correctness is measured against what real sites need.
- Quirks mode and legacy compatibility.
- Being a general-purpose OS browser for daily use — that is an aspiration, not a goal of this design phase.

## Alternatives Weighed

- **Wrap WebKit/Blink/Gecko**: rejected by the owner at inception — the entire point is an owned engine in the Servo/Ladybird class, and embedding any mainstream engine forecloses the lightness goal.
- **NetSurf-class ceiling (no JavaScript ever)**: rejected — modern-site compatibility is a hard requirement; a JS-less engine caps out below the goal.
- **QuickJS embedded in-process**: unresolved, not rejected — fastest path to real JS, but violates `forbid(unsafe_code)` at the worst possible surface. Decision deferred to the design phase with the process-isolation alternative.
- **Demand-driven memoized layout (salsa-style)**: downgraded — version-stamp invalidation preferred as the first implementation; memoization may replace it only if profiling demands.
- **Content-hashed tiles for cross-tab dedup**: descoped — hashing exists for damage tracking and scroll-as-blit, not dedup, and hashes must be computed at display-list build time, not per frame.
- **Build all three mechanisms as frameworks first**: rejected — extract each mechanism when its second consumer appears, to avoid framework-shaped waste.

## Key Decisions & Staging for Next Steps

1. Order of work: fonts (done, this session) → zero-copy atoms + string interning → tile store + dirty-region scrolling (the display-list change, done early before more paint features accrete) → scheduler skeleton as a cooperative executor + memory governor with damping → floats/position → version-stamp incremental layout → HTTP/1.1 + cookies + forms → flexbox → JavaScript seam decision.
2. Correctness infrastructure (layout dump + reference screenshots) ships with the tile store step, not later — it is the only way the compatibility claim stays honest.
3. The memory governor starts with exactly two registered caches (glyphs, decoded images) and damping rules (minimum residence time, budget hysteresis) from day one.
4. Every mechanism keeps the single-threaded path working; concurrency is never required, only permitted.
5. The JS engine decision (QuickJS-in-process vs separate process vs Rust engine) is the biggest open fork and must be settled before flexbox work finishes, because it shapes the scheduler's task model.
