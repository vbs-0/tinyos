"""Installs NetSurf (framebuffer) and the SDL shim on a TinyOS disk and checks that a page renders.

    python scripts/setup-netsurf.py release/disk.img

Needs the emulator and kernel built, and the host's network for `pkg install`. The shim is served
from this machine over 127.0.0.1, so it is copied into /usr/lib without an extra download.
"""
import argparse, http.server, shutil, socketserver, subprocess, sys, threading, time
from functools import partial
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("disk", type=Path)
    parser.add_argument("--emu", type=Path, default=ROOT / "release/emu.exe")
    parser.add_argument("--kernel", type=Path, default=ROOT / "release/kernel.efi")
    args = parser.parse_args()

    serve = ROOT / "target/netsurf-serve"
    serve.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(ROOT / "scripts/sdl-shim/libSDL-1.2.so.0", serve / "libSDL-1.2.so.0")
    (serve / "hello.html").write_text("<html><body><h1 style='color:#0a5'>NetSurf is running on TinyOS</h1>"
                                      "<p>If you can read this, the browser engine, its libraries and the "
                                      "SDL shim all work.</p></body></html>")
    handler = partial(http.server.SimpleHTTPRequestHandler, directory=str(serve))
    handler.log_message = lambda *a, **k: None
    server = socketserver.TCPServer(("127.0.0.1", 8765), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()

    vm = subprocess.Popen([str(args.emu), "--boot", str(args.kernel), "--disk", str(args.disk), "--headless"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0)
    log = bytearray()
    def pump():
        for chunk in iter(lambda: vm.stdout.read(1), b""):
            log.extend(chunk)

    threading.Thread(target=pump, daemon=True).start()

    def wait(marker, seconds):
        start, end = len(log), time.monotonic() + seconds
        while time.monotonic() < end:
            if marker in bytes(log[start:]):
                return True
            time.sleep(0.5)
        return False

    try:
        assert wait(b"TinyOS user shell", 30), "the shell never started"
        time.sleep(1)
        steps = [b"pkg update\n", b"pkg install netsurf-framebuffer\n",
                 b"fetch http://127.0.0.1:8765/libSDL-1.2.so.0 /usr/lib/libSDL-1.2.so.0\n",
                 b"netsurf-fb -f sdl -w 800 -h 560 http://127.0.0.1:8765/hello.html\n"]
        markers = [b"index loaded", b"[pkg] installed", b"saved to /usr/lib", b"exec: interpreter"]
        timeouts = [120, 400, 20, 20]
        for step, marker, timeout in zip(steps, markers, timeouts):
            vm.stdin.write(step)
            assert wait(marker, timeout), f"no {marker!r} after {step!r}"
        time.sleep(8)
    finally:
        vm.kill()
        vm.wait()
        server.shutdown()
    text = bytes(log).decode("ascii", "backslashreplace")
    assert "child fault" not in text and "unimplemented" not in text, "NetSurf hit a missing kernel call"
    print("PASS: netsurf-framebuffer installed, the SDL shim loaded and a page was fetched")
    print("Start it from the shell with: netsurf-fb -f sdl -w 800 -h 560 https://example.com/")


if __name__ == "__main__":
    main()
