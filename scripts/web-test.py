"""Checks the Browser's host web view end to end, without the internet.

A local page paints its own background with JavaScript. TinyOS opens the Browser, the typed address
reaches the PC's Chrome or Edge, and the picture that comes back must be that colour. A text renderer
cannot pass this, because the colour only exists once the script has run.

    python scripts/web-test.py release/disk.img
"""

import argparse
import http.server
import shutil
import socketserver
import subprocess
import tempfile
import threading
import time
from functools import partial
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
MAGENTA = (255, 0, 255)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("disk", type=Path, help="Disk image; tested on a copy")
    parser.add_argument("--emu", type=Path, default=ROOT / "release/emu.exe")
    parser.add_argument("--kernel", type=Path, default=ROOT / "release/kernel.efi")
    args = parser.parse_args()

    with tempfile.TemporaryDirectory(prefix="tinyos-web-test-") as scratch:
        scratch = Path(scratch)
        (scratch / "site").mkdir()
        (scratch / "site/index.html").write_text(
            "<html><body style='background:#fff'><script>document.body.style.background='#ff00ff'</script></body></html>"
        )
        handler = partial(http.server.SimpleHTTPRequestHandler, directory=str(scratch / "site"))
        handler.log_message = lambda *a, **k: None
        server = socketserver.TCPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        port = server.server_address[1]

        disk = scratch / "disk.img"
        shutil.copyfile(args.disk, disk)
        shot = scratch / "shot.png"
        env = {"TINYOS_WEBVIEW_PROFILE": str(scratch / "profile")}
        # Double-click the Browser icon, then leave the pointer off the page.
        inject = "3000:48:344:0;3200:48:344:1;3320:48:344:0;3440:48:344:1;3560:48:344:0;4000:20:700:0"
        import os

        vm = subprocess.Popen(
            [str(args.emu), "--boot", str(args.kernel), "--disk", str(disk), "--headless", "--inject", inject, "--shot", str(shot), "22"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env={**os.environ, **env},
        )
        try:
            time.sleep(7.0)
            vm.stdin.write(f"http://127.0.0.1:{port}/\n".encode())
            vm.stdin.flush()
            output, _ = vm.communicate(timeout=90)
        finally:
            if vm.poll() is None:
                vm.kill()
            server.shutdown()
        text = output.decode("utf-8", "replace")
        if "Chrome or Edge was not found" in text:
            print("SKIP: no Chrome or Edge on this PC, so there is no host web view to test")
            return
        assert shot.exists(), "no screenshot was taken"
        image = Image.open(shot).convert("RGB")
        left, top, right, bottom = 300, 300, 700, 500  # inside the Browser window's page area
        region = image.crop((left, top, right, bottom))
        pixels = list(region.get_flattened_data()) if hasattr(region, "get_flattened_data") else list(region.getdata())
        share = sum(1 for p in pixels if p == MAGENTA) / len(pixels)
        print(f"magenta share of the page area: {share:.0%}")
        assert share > 0.9, "the script's colour never reached the Browser window"
        print("PASS: the Browser shows a page that only exists after JavaScript ran")


if __name__ == "__main__":
    main()
