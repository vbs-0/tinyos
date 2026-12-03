"""End-to-end test: tinyweb inside TinyOS fetches and renders real images.

A local server offers a page with a green PNG, a red JPEG and a blue GIF, each lossless-checkable
in the window screenshot. The page cannot pass unless the guest fetched the images through the
kernel, decoded them and painted them scaled into the program window.

    python scripts/tinyweb-img-test.py release/disk.img
"""

import argparse
import shutil
import socketserver
import struct
import subprocess
import tempfile
import threading
import time
import zlib
from functools import partial
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from queue import Empty, Queue
from time import monotonic

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent

GREEN = (0, 200, 0)      # PNG: lossless, exact
RED = (220, 0, 0)        # JPEG: lossy, tolerance
BLUE = (0, 0, 220)       # GIF: lossless, exact


def solid_png(width, height, rgb):
    raw = b"".join(b"\x00" + bytes(rgb) * width for _ in range(height))
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


class Pages(BaseHTTPRequestHandler):
    png = solid_png(160, 100, GREEN)

    def do_GET(self):
        if self.path == "/green.png":
            body, kind = self.png, "image/png"
        elif self.path == "/red.jpg":
            body, kind = Path(self.server.fixture / "red.jpg").read_bytes(), "image/jpeg"
        elif self.path == "/blue.gif":
            body, kind = Path(self.server.fixture / "blue.gif").read_bytes(), "image/gif"
        elif self.path == "/":
            body = b"""<html><head><title>img page</title></head><body>
<h1>image test page</h1>
<p><img src="/green.png"></p>
<p><img src="/red.jpg"></p>
<p><img src="/blue.gif" width="150"></p>
</body></html>"""
            kind = "text/html"
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("disk", type=Path, help="Disk image; tested on a copy")
    parser.add_argument("--emu", type=Path, default=ROOT / "target/release/emu.exe")
    parser.add_argument("--kernel", type=Path, default=ROOT / "target/x86_64-unknown-uefi/release/kernel.efi")
    args = parser.parse_args()

    with tempfile.TemporaryDirectory(prefix="tinyos-tw-img-") as scratch:
        scratch = Path(scratch)
        # Fixture images: a red JPEG and a blue GIF written by PIL (a real encoder).
        Image.new("RGB", (150, 90), RED).save(scratch / "red.jpg", quality=92)
        Image.new("P", (120, 70)).save(scratch / "blue.gif")  # placeholder, replaced below
        gif = Image.new("RGB", (120, 70), BLUE).convert("P", palette=Image.ADAPTIVE, colors=4)
        gif.save(scratch / "blue.gif")

        server = ThreadingHTTPServer(("127.0.0.1", 0), Pages)
        server.fixture = scratch
        threading.Thread(target=server.serve_forever, daemon=True).start()
        port = server.server_address[1]

        disk = scratch / "disk.img"
        shutil.copyfile(args.disk, disk)
        shot = scratch / "shot.png"
        vm = subprocess.Popen(
            [str(args.emu.resolve()), "--boot", str(args.kernel.resolve()), "--disk", str(disk),
             "--headless", "--shot", str(shot), "24"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0,
        )
        chunks = Queue()
        log = bytearray()

        def pump():
            for chunk in iter(lambda: vm.stdout.read(4096), b""):
                chunks.put(chunk)
            chunks.put(b"")

        def expect(marker, timeout=20):
            deadline = monotonic() + timeout
            while True:
                found = log.find(marker)
                if found >= 0:
                    return
                try:
                    chunk = chunks.get(timeout=max(0, deadline - monotonic()))
                except Empty:
                    raise AssertionError(f"timed out waiting for {marker!r}; tail: {bytes(log[-500:])!r}") from None
                if not chunk:
                    raise AssertionError(f"emulator exited before {marker!r}")
                log.extend(chunk)

        threading.Thread(target=pump, daemon=True).start()
        try:
            expect(b"TinyOS user shell\n")
            time.sleep(1.0)
            vm.stdin.write(f"tinyweb http://127.0.0.1:{port}/\n".encode())
            vm.stdin.flush()
            expect(b"tinyweb: 3 images decoded\n", timeout=20)
            print("PASS: the guest reports three decoded images")
        finally:
            pass
        # Wait for the scheduled screenshot, then check the pixels.
        deadline = monotonic() + 30
        while not shot.exists() and monotonic() < deadline:
            time.sleep(0.5)
        if vm.poll() is None:
            vm.terminate()
        server.shutdown()
        assert shot.exists(), "no screenshot was taken"

        image = Image.open(shot).convert("RGB")
        pixels = list(image.get_flattened_data()) if hasattr(image, "get_flattened_data") else list(image.getdata())
        green = sum(1 for p in pixels if p == GREEN)
        blue = sum(1 for p in pixels if p == BLUE)
        red = sum(1 for p in pixels if abs(p[0] - RED[0]) < 24 and p[1] < 40 and p[2] < 40)
        print(f"exact green pixels: {green}, exact blue pixels: {blue}, red-ish pixels: {red}")
        assert green > 3000, "the PNG's green never reached the window"
        assert blue > 3000, "the GIF's blue never reached the window"
        assert red > 3000, "the JPEG's red never reached the window"
        print("PASS: tinyweb in TinyOS renders PNG, JPEG and GIF fetched over the network")


if __name__ == "__main__":
    main()
