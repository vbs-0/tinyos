"""Boot TinyOS headless under the emulator, type commands into the shell, print the serial log.

   python scripts/vm-run.py [--wait SECONDS] [--shot out.png SECONDS] [--inject SCRIPT] COMMAND...

Each COMMAND is typed into the guest shell in order. After the last one the log is collected for
--wait seconds (default 20), then the VM is stopped and everything the guest printed is shown.
"""
import argparse, shutil, subprocess, sys, tempfile, threading, time
from pathlib import Path
from queue import Queue, Empty
from time import monotonic

parser = argparse.ArgumentParser()
parser.add_argument("--wait", type=int, default=20)
parser.add_argument("--shot", nargs=2, metavar=("PNG", "SECONDS"))
parser.add_argument("--inject")
parser.add_argument("--kernel")
parser.add_argument("--until", help="stop early once this text appears in the log")
parser.add_argument("commands", nargs="*")
args = parser.parse_args()

root = Path(__file__).resolve().parent.parent
scratch = Path(tempfile.mkdtemp(prefix="vmrun-"))
disk = scratch / "disk.img"
shutil.copyfile(root / "release/disk.img", disk)
cmd = [str(root / "target/release/emu.exe"), "--boot", args.kernel or str(root / "target/x86_64-unknown-uefi/release/kernel.efi"), "--disk", str(disk), "--headless"]
if args.shot:
    cmd += ["--shot", str(Path(args.shot[0]).resolve()), args.shot[1]]
if args.inject:
    cmd += ["--inject", args.inject]
vm = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0)
chunks = Queue()
log = bytearray()


def pump():
    for chunk in iter(lambda: vm.stdout.read(4096), b""):
        chunks.put(chunk)
    chunks.put(b"")


def collect(seconds, marker=None):
    deadline = monotonic() + seconds
    while True:
        if marker is not None and log.find(marker) >= 0:
            return True
        try:
            chunk = chunks.get(timeout=max(0.01, deadline - monotonic()))
        except Empty:
            return False
        if not chunk:
            return False
        log.extend(chunk)
        if monotonic() > deadline:
            return False


threading.Thread(target=pump, daemon=True).start()
if not collect(40, b"TinyOS user shell\n"):
    print("(shell never appeared)")
time.sleep(1)
for command in args.commands:
    vm.stdin.write((command + "\n").encode())
    vm.stdin.flush()
    time.sleep(0.5)
collect(args.wait, args.until.encode() if args.until else None)
if vm.poll() is None:
    vm.terminate()
text = bytes(log).decode("utf-8", "replace")
sys.stdout.write(text[-20000:] if len(text) > 20000 else text)
if args.shot:
    time.sleep(1)
    print("\nshot:", args.shot[0], "exists" if Path(args.shot[0]).exists() else "MISSING")
