"""Exercise w3m over a real guest TTY and a local, two-page HTTP fixture."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from queue import Empty, Queue
import shutil
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread
from time import monotonic


ROOT = Path(__file__).resolve().parent.parent
PROMPT = b"tinyos> "
ENTER_ALT = b"\x1b[?1049h"
LEAVE_ALT = b"\x1b[?1049l"


class Pages(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/":
            title, body = "TinyOS Start", '<a href="/next">Follow this link</a>'
        elif self.path == "/next":
            title, body = "TinyOS Destination", "The link led to a second page."
        else:
            self.send_error(404)
            return
        page = f"<html><title>{title}</title><body>{body}</body></html>".encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(page)))
        self.end_headers()
        self.wfile.write(page)

    def log_message(self, *_):
        pass


def check_guest(vm, port):
    chunks = Queue()
    log = bytearray()
    cursor = 0

    def pump():
        for chunk in iter(lambda: vm.stdout.read(4096), b""):
            chunks.put(chunk)
        chunks.put(b"")

    def expect(marker, reject=None):
        nonlocal cursor
        deadline = monotonic() + 20
        while True:
            found = log.find(marker, cursor)
            bad = log.find(reject, cursor) if reject else -1
            if bad >= 0 and (found < 0 or bad < found):
                raise AssertionError(f"Received {reject!r} before {marker!r}")
            if found >= 0:
                cursor = found + len(marker)
                return
            try:
                chunk = chunks.get(timeout=max(0, deadline - monotonic()))
            except Empty:
                raise AssertionError(f"Timed out waiting for {marker!r}") from None
            if not chunk:
                raise AssertionError(f"Emulator exited before {marker!r}")
            log.extend(chunk)

    Thread(target=pump, daemon=True).start()
    try:
        # The emulator flushes serial output at newlines, not at the shell prompt.
        expect(b"TinyOS user shell\n")
        vm.stdin.write(f"w3m -o confirm_qq=0 http://127.0.0.1:{port}/\n".encode())
        expect(ENTER_ALT)
        expect(b"<TinyOS Start>", reject=LEAVE_ALT)
        vm.stdin.write(b"\t\n")
        expect(b"<TinyOS Destination>", reject=LEAVE_ALT)
        vm.stdin.write(b"q")
        expect(LEAVE_ALT)
        vm.stdin.write(b"echo tinyos-history-check\n")
        expect(PROMPT)
        expect(b"echo tinyos-history-check\n")
        message = b"\ntinyos-history-check\n"
        expect(message[1:])
        print("PASS: w3m enters the alternate screen, follows a link, and quits to the shell")

        vm.stdin.write(b"\x81\n")  # Up
        expect(message)
        vm.stdin.write(b"\x81\x82\necho tinyos-after-down\n")  # Up, then Down to a blank line
        expect(b"\ntinyos-after-down\n", reject=message)
        print("PASS: Up recalls the previous command and Down clears it")
    except AssertionError:
        print(log[-8192:].decode("ascii", errors="backslashreplace"))
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("disk", type=Path, help="Disk image with w3m already installed; tested on a copy")
    parser.add_argument("--emu", type=Path, default=ROOT / "target/release/emu.exe")
    parser.add_argument("--kernel", type=Path, default=ROOT / "target/x86_64-unknown-uefi/release/kernel.efi")
    args = parser.parse_args()

    with TemporaryDirectory(prefix="tinyos-w3m-") as scratch, ThreadingHTTPServer(("127.0.0.1", 0), Pages) as server:
        disk = Path(scratch) / "disk.img"
        shutil.copyfile(args.disk, disk)
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            with subprocess.Popen(
                [str(args.emu.resolve()), "--boot", str(args.kernel.resolve()), "--disk", str(disk), "--headless"],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0,
            ) as vm:
                try:
                    check_guest(vm, server.server_port)
                finally:
                    if vm.poll() is None:
                        vm.terminate()
                    vm.wait(timeout=5)
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
