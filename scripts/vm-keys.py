"""Boot TinyOS, launch a command, then send timed keystrokes and screenshot.

   python scripts/vm-keys.py --shot out.png AT_SECONDS --script "MS:hexbytes;MS:hexbytes" COMMAND...
"""
import argparse, shutil, subprocess, sys, tempfile, threading, time
from pathlib import Path
from queue import Queue, Empty
from time import monotonic

parser = argparse.ArgumentParser()
parser.add_argument("--shot", nargs=2, metavar=("PNG", "SECONDS"), required=True)
parser.add_argument("--keys", required=True, help="semicolon-separated ms:hexbyte list, bytes sent at ms offsets after launch")
parser.add_argument("--kernel")
parser.add_argument("--wait", type=int, default=30)
parser.add_argument("command")
args = parser.parse_args()

root = Path(__file__).resolve().parent.parent
scratch = Path(tempfile.mkdtemp(prefix="vmkeys-"))
disk = scratch / "disk.img"
shutil.copyfile(root / "release/disk.img", disk)
cmd = [str(root / "target/release/emu.exe"), "--boot", args.kernel or str(root / "target/x86_64-unknown-uefi/release/kernel.efi"),
       "--disk", str(disk), "--headless", "--shot", str(Path(args.shot[0]).resolve()), args.shot[1]]
vm = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0)
chunks = Queue()
log = bytearray()

def pump():
    for chunk in iter(lambda: vm.stdout.read(4096), b""):
        chunks.put(chunk)
    chunks.put(b"")

threading.Thread(target=pump, daemon=True).start()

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

def send(data):
    vm.stdin.write(data)
    vm.stdin.flush()

if not collect(40, b"TinyOS user shell\n"):
    print("(shell never appeared)")
time.sleep(1)
send((args.command + "\n").encode())

# timed keystrokes, ms offsets measured from just after the command was sent
start = monotonic()
steps = []
for part in args.keys.split(";"):
    if not part.strip():
        continue
    ms, hexbytes = part.split(":", 1)
    steps.append((int(ms), bytes.fromhex(hexbytes)))
steps.sort()
for ms, data in steps:
    wait = ms / 1000 - (monotonic() - start)
    if wait > 0:
        time.sleep(wait)
    send(data)

collect(args.wait)
if vm.poll() is None:
    vm.terminate()
text = bytes(log).decode("utf-8", "replace")
sys.stdout.write(text[-20000:] if len(text) > 20000 else text)
time.sleep(1)
print("\nshot:", args.shot[0], "exists" if Path(args.shot[0]).exists() else "MISSING")
