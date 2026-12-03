"""Boot TinyOS, open a URL in tinyweb, save a screenshot. Not a test; a looking glass.
   python scripts/tw-visual.py <url> <out.png> [seconds]"""
import shutil, subprocess, sys, tempfile, threading, time
from pathlib import Path
from queue import Queue, Empty
from time import monotonic

url = sys.argv[1]
out = Path(sys.argv[2]).resolve()
wait = int(sys.argv[3]) if len(sys.argv) > 3 else 40
root = Path(__file__).resolve().parent.parent
scratch = Path(tempfile.mkdtemp(prefix="twvisual-"))
disk = scratch / "disk.img"
shutil.copyfile(root / "release/disk.img", disk)
vm = subprocess.Popen(
    [str(root / "target/release/emu.exe"), "--boot", str(root / "target/x86_64-unknown-uefi/release/kernel.efi"),
     "--disk", str(disk), "--headless", "--shot", str(out), str(wait)],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0)
chunks = Queue()
log = bytearray()
def pump():
    for chunk in iter(lambda: vm.stdout.read(4096), b""):
        chunks.put(chunk)
    chunks.put(b"")
def expect(marker, timeout=25):
    deadline = monotonic() + timeout
    while True:
        if log.find(marker) >= 0:
            return True
        try:
            chunk = chunks.get(timeout=max(0, deadline - monotonic()))
        except Empty:
            return False
        if not chunk:
            return False
        log.extend(chunk)
threading.Thread(target=pump, daemon=True).start()
expect(b"TinyOS user shell\n")
time.sleep(1)
vm.stdin.write(f"tinyweb {url}\n".encode())
vm.stdin.flush()
expect(b"tinyweb:", timeout=30)
line = [l for l in bytes(log).decode('ascii', 'replace').splitlines() if 'images decoded' in l]
print(line[-1] if line else "(no decode line)")
tail = bytes(log[-2000:]).decode('ascii', 'replace')
deadline = monotonic() + wait + 15
while not out.exists() and monotonic() < deadline:
    time.sleep(0.5)
print("shot:", out if out.exists() else "MISSING")
if vm.poll() is None:
    vm.terminate()
for interesting in ('panic', 'fault', 'error'):
    if interesting in tail:
        print("KERNEL LOG TAIL:", tail)
        break
