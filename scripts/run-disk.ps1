$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$kernel = 'target\x86_64-unknown-uefi\release\kernel.efi'
if (-not (Test-Path $kernel)) { throw "kernel not built: $kernel" }

New-Item -ItemType Directory -Force -Path 'esp\EFI\BOOT' | Out-Null
Copy-Item $kernel 'esp\EFI\BOOT\BOOTX64.EFI' -Force
if (-not (Test-Path 'edk2-vars.fd')) {
    Copy-Item 'C:\Program Files\qemu\share\edk2-i386-vars.fd' 'edk2-vars.fd'
}

if (-not (Test-Path 'disk.img')) {
    $bytes = [byte[]]::new(1MB)
    $signature = [Text.Encoding]::ASCII.GetBytes('TINYOS')
    $signature.CopyTo($bytes, 0)
    [IO.File]::WriteAllBytes((Join-Path $root 'disk.img'), $bytes)
}

& 'C:\Program Files\qemu\qemu-system-x86_64.exe' -machine q35 -m 256 `
    -drive "if=pflash,format=raw,readonly=on,file=C:\Program Files\qemu\share\edk2-x86_64-code.fd" `
    -drive "if=pflash,format=raw,file=$root\edk2-vars.fd" `
    -drive "format=raw,file=fat:rw:$root\esp" `
    -drive "file=$root\disk.img,format=raw,if=none,id=disk0" `
    -device "virtio-blk-pci,drive=disk0,disable-modern=on" `
    -serial stdio -display gtk -net none
