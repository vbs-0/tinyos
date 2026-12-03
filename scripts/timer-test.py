"""Check that the guest's "100 Hz" timer really ticks at about 100 Hz in the emulator.

The desktop polls the mouse from this timer while the shell is idle, so a slow timer makes the
pointer lag and swallows short clicks. The kernel prints "timer: N ticks" at N = 100, 200 and 300.
"""

import argparse
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
from threading import Thread
from queue import Empty, Queue
from time import monotonic


ROOT = Path(__file__).resolve().parent.parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("disk", type=Path, help="Disk image; tested on a copy")
    parser.add_argument("--emu", type=Path, default=ROOT / "target/release/emu.exe")
    parser.add_argument("--kernel", type=Path, default=ROOT / "target/x86_64-unknown-uefi/release/kernel.efi")
    args = parser.parse_args()

    with TemporaryDirectory(prefix="tinyos-timer-") as scratch:
        disk = Path(scratch) / "disk.img"
        shutil.copyfile(args.disk, disk)
        vm = subprocess.Popen(
            [str(args.emu.resolve()), "--boot", str(args.kernel.resolve()), "--disk", str(disk), "--headless"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0,
        )
        lines = Queue()

        def pump():
            for line in iter(vm.stdout.readline, b""):
                lines.put((monotonic(), line))

        Thread(target=pump, daemon=True).start()
        seen = {}
        deadline = monotonic() + 30
        try:
            while "300" not in seen and monotonic() < deadline:
                try:
                    when, line = lines.get(timeout=1)
                except Empty:
                    continue
                if b"timer: 100 Hz on vector 32" in line:
                    seen["start"] = when
                for count in ("100", "200", "300"):
                    if line.strip() == f"timer: {count} ticks".encode():
                        seen[count] = when
        finally:
            vm.kill()
            vm.wait()
        assert "start" in seen and "300" in seen, f"timer ticks never reached 300: {sorted(seen)}"
        elapsed = seen["300"] - seen["start"]
        print(f"300 timer ticks took {elapsed:.2f} s (expected about 3 s)")
        assert 2.7 <= elapsed <= 3.6, "the guest timer is not running at 100 Hz"
        print("PASS: guest timer runs at 100 Hz")


if __name__ == "__main__":
    main()
