# quickjs engine port — validated foundation (2026-12-05)

## Why
boa 0.22 has superlinear compile appetite on multi-MB minified bundles (speedtest's
4.4MB bundle: crashes even at 3GB RAM after 6.5 minutes — proven). quickjs is the
replacement decision; this file records the validated toolchain recipe.

## VALIDATED: rquickjs cross-compiles to x86_64-unknown-linux-musl on this machine

Working recipe (target/qjspike proves it — hello-world musl binary linked):
1. zig 0.14.0 at target/zigroot/zig-windows-x86_64-0.14.0/zig.exe (download zip from ziglang.org)
2. CC_x86_64_unknown_linux_musl = "python <abs>/target/zigccwrap.py"
   (wrapper strips --target= LLVM triples and -march= flags zig rejects)
3. AR_x86_64_unknown_linux_musl = "<abs>/zig.exe ar"
4. CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = rust-lld  (bare, no args)
5. spike crate needs empty [workspace] in its Cargo.toml (repo workspace interferes)
6. rquickjs = "0.9" builds clean — pregenerated bindings, no libclang needed

## Next steps (multi-session)
- decisive measurement: eval target/bundle.js (real 4.4MB speedtest bundle, cached) in
  quickjs — time + memory — the proof the engine solves the problem class
- bridge rewrite: apps/tinyweb/src/js.rs boa->rquickjs (~2000 lines, mechanical but careful)
- prelude.js mostly survives (pure JS)
- event loop: rquickjs promise job queue pump replaces boa's
- THEN speedtest retest; Workers still absent (separate problem)
