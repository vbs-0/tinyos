# tinyweb architecture and roadmap

The goal: the lightest browser engine that still renders real websites, in safe Rust, `no_std`,
no Chromium code anywhere. The weight class is Servo, Ladybird, Ultralight and WPE WebKit — but
each of those is millions of lines. tinyweb stays small by choosing designs that are simple
*and* fast, and by treating every dependency as a liability.

This document maps the full surface of a browser engine, the bottleneck in each area, and the
design chosen to attack it. It is the plan of record; update it as the implementation lands.

## The pipeline and where the time goes

```
bytes → HTML parse → DOM → style → layout → display list → raster → composite → screen
```

A browser is slow in four places: parsing big documents, restyling after changes, layout,
and rasterization. Everything below is organized around those four, plus the two correctness
chasms (CSS layout completeness, JavaScript).

## 1. Networking

**Now:** the embedder fetches (TinyOS kernel sockets; HTTPS via the emulator's host TLS).
Redirects are not followed, no cookies, no compression, no connection reuse, one fetch at a time.

**Design:** a small `no_std` HTTP/1.1 client inside the crate behind a stream trait the embedder
implements (so TLS stays outside). Keep-alive with a tiny connection pool, gzip/deflate/br
content-encoding (inflate already ships for PNG), proper redirect and content-type handling,
and a cookie jar with correct domain/path rules — cookies are what make modern sites log in,
not JavaScript cleverness. Fetch orchestration becomes concurrent-but-single-threaded: an event
loop with nonblocking reads, which is also exactly what JavaScript timers/promises will need later.
One event loop design now serves both.

**Bottleneck to avoid:** per-request allocation churn; the response buffer should be reused.

## 2. HTML parser and DOM

**Now:** a forgiving tokenizer/tree builder covers the common cases; the DOM is an arena of
nodes in one `Vec` — cache-friendly, no reference counting, no cycles to leak.

**Design:** keep the arena DOM (it is the right call — Ladybird uses GC, Servo uses reference
counting; both pay for it). Grow spec coverage: `<table>` foster parenting, `<template>`, the
full entities table, encoding sniffing (most of the world is UTF-8; legacy encodings via a small
mapping table, not the full WHATWG encoding crate). DOM mutation methods with stable node ids
are the precondition for JavaScript: insertion/removal invalidates style and layout
incrementally rather than re-parsing.

**Bottleneck:** the layout atoms currently *clone every word* of text. Atoms must become
(node, range) pairs into the DOM text — zero-copy — before profiling anything else.

## 3. CSS parser and style resolution

**Now:** selectors with specificity/inheritance, `@media`, a sane property subset.

**Design:** rule indexing (id/class buckets) so style resolution is not O(rules × nodes) —
this is the first scaling cliff on real pages. Computed-style sharing: most nodes share most
values; a small interned style struct beats the current full copy per node. Then cascade
completeness: `!important` layering, inheritance of the remaining properties, `var()` maybe
(deferred — it infects everything with substitution order).

## 4. Layout

**Now:** block, inline, tables. Missing: floats, `position`, flexbox, grid — which is why modern
pages fall apart linearly.

**Design, in order:**
1. **Baseline-correct inline layout with real font metrics** (in progress) — everything else
   measures wrong until text measures right.
2. **Floats** — 90s-web and Wikipedia need them; small state machine addition to inline layout.
3. **`position` relative/absolute/fixed** — a second positioning pass over the layout tree;
   enables sticky headers, modals, dropdowns.
4. **Flexbox** — the modern workhorse; implement as a distinct layout algorithm over the same
   box tree. Grid last (biggest spec, least incremental benefit for content sites).

**Bottleneck:** whole-page relayout on every change. Layout must become incremental: dirty bits
per subtree, relayout only what a resize/mutation invalidates. The display list is already flat
and cache-friendly — keep it that way; do not introduce a persistent render tree with pointers.

## 5. Rasterization and compositing

**Now:** software raster into the framebuffer; correct, simple, single-threaded.

**Design:** the performance hierarchy, cheapest first:
- **Don't repaint what didn't change.** Dirty rectangles for input feedback; tile cache for
  scrolling (scroll becomes a blit, not a repaint — the single biggest perceived-speed win).
- **Don't raster what isn't visible.** The display list is already culled; extend to tiles.
- **Make the hot loops vectorizable.** Alpha-blended blits and scaled image copies in
  SIMD-friendly form (x86_64 SSE2 is baseline; AVX2 behind runtime detection). Glyph coverage
  cache so text rasterizes once per glyph per size, not per frame.
- **GPU when hardware exists.** TinyOS has no GPU drivers yet; when it does, the tile cache
  maps directly onto textures. Design the tile interface so a GPU compositor can replace the
  blitter without touching layout or paint. Do not write GPU abstractions before then — YAGNI.

Assembly is not the answer here: rasterization is memory-bound, and Rust emits the same vector
code as C when loops are shaped right. Profile-driven, always.

## 6. JavaScript — the chasm

**Design:** QuickJS (MIT, ~1 MB, ES2023-complete) behind a narrow embedding interface, not a
Rust reimplementation — writing a competitive JS engine is a decade. The hard part is not the
language, it is the DOM bindings: the arena DOM gains mutation methods, events dispatch through
a small listener table, and re-style/re-layout happens incrementally per mutation. Execution
model: the same single-threaded event loop as networking (§1), microtasks drained per the
spec's simple cases. `fetch`/XHR, timers, then the DOM API surface sites actually use
(querySelector, classList, innerHTML, addEventListener, style mutation).

Honest expectation: this is the largest single item on this page, measured in months. It is
also what separates a renderer from a browser. Everything above is ordered so that when JS
lands, the invalidation machinery it needs already exists.

## 7. Security and sandboxing

tinyweb's sandbox is the operating system, not the engine: on TinyOS the browser already runs
as a user process touching the world through four narrow syscalls (fetch, window open/draw,
events). As TinyOS gains per-process address spaces, the design becomes: one renderer process
per tab, no direct file access, network only through the fetch service. Inside the engine:
`forbid(unsafe_code)` holds, all decoders fail closed with dimension caps, and every allocation
driven by network input is size-capped. The biggest real-world win is process isolation, and
that is kernel work — the engine stays out of the way of it.

## 8. Memory management

Arenas for DOM and display list (bulk free per page), interned styles, zero-copy text atoms,
bounded caches with simple eviction (glyphs, images, tiles). No garbage collector, ever; page
teardown is one big drop. Memory ceiling enforced per resource class so one page cannot eat the
machine — already true for images, extend to everything.

## The order of attack

1. TrueType text with correct metrics and a glyph cache (in progress)
2. Zero-copy atoms + rule indexing (the cheap scaling fixes)
3. Floats, then `position`
4. HTTP/1.1 client: keep-alive, compression, cookies, redirects
5. Tile cache + dirty-region scrolling
6. Flexbox
7. JavaScript + DOM mutation + events (the long pole; start after 3 lands)
8. Incremental relayout (needed by 7, useful before)

Each step ships working and tested. There is no big-bang rewrite anywhere in this plan.
