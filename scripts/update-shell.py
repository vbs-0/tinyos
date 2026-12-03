"""Replace the shell program inside an existing TinyOS disk image, keeping installed packages.

The disk starts with a header sector (b"TINYOS2", ELF start sector, ELF length) followed by the
shell ELF; package data lives from sector 2048 on, so the shell can be swapped in place.

    python scripts/update-shell.py release/disk.img
"""

import argparse
from pathlib import Path
import struct

ROOT = Path(__file__).resolve().parent.parent
SECTOR = 512
FILESYSTEM_SECTOR = 2048


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("disk", type=Path)
    parser.add_argument("--elf", type=Path, default=ROOT / "user/target/x86_64-unknown-none/release/user")
    args = parser.parse_args()

    elf = args.elf.read_bytes()
    assert elf[:4] == b"\x7fELF", f"{args.elf} is not an ELF file"
    room = (FILESYSTEM_SECTOR - 1) * SECTOR
    assert len(elf) <= room, f"shell is {len(elf)} bytes, only {room} fit before the package area"
    header = bytearray(SECTOR)
    header[0:8] = b"TINYOS2\x00"
    header[8:16] = struct.pack("<Q", 1)
    header[16:24] = struct.pack("<Q", len(elf))
    with args.disk.open("r+b") as disk:
        disk.seek(0)
        disk.write(header)
        disk.write(elf)
    print(f"{args.disk}: shell updated ({len(elf)} bytes); packages untouched")


if __name__ == "__main__":
    main()
