$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

$env:Path = "C:\mingw64\bin;$env:Path"
cargo +stable-x86_64-pc-windows-gnu build -p kernel --release --target x86_64-unknown-uefi
& (Join-Path $PSScriptRoot 'make-disk.ps1')

$release = Join-Path $root 'release'
New-Item -ItemType Directory -Force -Path $release | Out-Null

Copy-Item 'target\x86_64-unknown-uefi\release\kernel.efi' (Join-Path $release 'kernel.efi') -Force
Copy-Item 'disk.img' (Join-Path $release 'disk.img') -Force
Copy-Item 'README.md' (Join-Path $release 'README.md') -Force

$runScript = @'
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
'@
Set-Content -Path (Join-Path $release 'run.ps1') -Value $runScript -Encoding UTF8

$zip = Join-Path $release 'tinyos.zip'
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path (Join-Path $release 'kernel.efi'), (Join-Path $release 'disk.img'), (Join-Path $release 'run.ps1'), (Join-Path $release 'README.md') -DestinationPath $zip

Get-Item $zip | Select-Object Name, @{n='MB';e={[math]::Round($_.Length/1MB,2)}} | Format-Table -AutoSize



