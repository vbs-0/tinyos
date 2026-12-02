$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$qemu = 'C:\Program Files\qemu\qemu-system-x86_64.exe'
if (-not (Test-Path $qemu)) { throw 'QEMU not found: install it first (winget install SoftwareFreedomConservancy.QEMU)' }
New-Item -ItemType Directory -Force -Path "$here\esp\EFI\BOOT" | Out-Null
Copy-Item "$here\kernel.efi" "$here\esp\EFI\BOOT\BOOTX64.EFI" -Force
if (-not (Test-Path "$here\edk2-vars.fd")) { Copy-Item 'C:\Program Files\qemu\share\edk2-i386-vars.fd' "$here\edk2-vars.fd" }
& $qemu -machine q35 -m 256 `
    -drive "if=pflash,format=raw,readonly=on,file=C:\Program Files\qemu\share\edk2-x86_64-code.fd" `
    -drive "if=pflash,format=raw,file=$here\edk2-vars.fd" `
    -drive "format=raw,file=fat:rw:$here\esp" `
    -drive "file=$here\disk.img,format=raw,if=none,id=disk0" `
    -device "virtio-blk-pci,drive=disk0,disable-modern=on" `
    -device "virtio-keyboard-pci" `
    -serial stdio -display gtk -netdev user,id=n0 -device virtio-net-pci,netdev=n0,disable-legacy=on
