$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$env:Path = "$env:USERPROFILE\.cargo\bin;C:\mingw64\bin;$env:Path"

cargo +stable-x86_64-pc-windows-gnu build -p kernel --release --target x86_64-unknown-uefi
cargo +stable-x86_64-pc-windows-gnu build -p emu --release
& (Join-Path $PSScriptRoot 'make-disk.ps1')
# Optional: bake python3 into the shipped disk (needs network). The current release
# disk was produced this way; see scripts/preinstall-python.ps1.
# & (Join-Path $PSScriptRoot 'preinstall-python.ps1')

$release = Join-Path $root 'release'
New-Item -ItemType Directory -Force -Path $release | Out-Null

Copy-Item 'target\x86_64-unknown-uefi\release\kernel.efi' (Join-Path $release 'kernel.efi') -Force
Copy-Item 'target\release\emu.exe' (Join-Path $release 'emu.exe') -Force
Copy-Item 'disk.img' (Join-Path $release 'disk.img') -Force
Copy-Item 'README.md' (Join-Path $release 'README.md') -Force
Copy-Item 'release\install-dualboot.ps1' (Join-Path $release 'install-dualboot.ps1') -Force

# Default launcher: the TinyOS emulator. Needs only Windows Hypervisor Platform.
$runCmd = '@echo off' + "`r`n" + '"%~dp0emu.exe" --boot "%~dp0kernel.efi" --disk "%~dp0disk.img"' + "`r`n"
[IO.File]::WriteAllText((Join-Path $release 'run.cmd'), $runCmd, (New-Object Text.ASCIIEncoding))

# Optional launcher: QEMU + OVMF.
$qemuScript = @'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$qemu = 'C:\Program Files\qemu\qemu-system-x86_64.exe'
if (-not (Test-Path $qemu)) { throw 'QEMU not found: install it first (winget install SoftwareFreedomConservancy.QEMU)' }
New-Item -ItemType Directory -Force -Path "$here\esp\EFI\BOOT" | Out-Null
Copy-Item "$here\kernel.efi" "$here\esp\EFI\BOOT\BOOTX64.EFI" -Force
if (-not (Test-Path "$here\edk2-vars.fd")) { Copy-Item 'C:\Program Files\qemu\share\edk2-i386-vars.fd' "$here\edk2-vars.fd" }
& $qemu -machine q35 -m 768 `
    -drive "if=pflash,format=raw,readonly=on,file=C:\Program Files\qemu\share\edk2-x86_64-code.fd" `
    -drive "if=pflash,format=raw,file=$here\edk2-vars.fd" `
    -drive "format=raw,file=fat:rw:$here\esp" `
    -drive "file=$here\disk.img,format=raw,if=none,id=disk0" `
    -device "virtio-blk-pci,drive=disk0,disable-modern=on" `
    -device "virtio-keyboard-pci" `
    -serial stdio -display gtk -netdev user,id=n0 -device virtio-net-pci,netdev=n0,disable-legacy=on
'@
Set-Content -Path (Join-Path $release 'run-qemu.ps1') -Value $qemuScript -Encoding UTF8

$zip = Join-Path $release 'tinyos.zip'
if (Test-Path $zip) { Remove-Item $zip -Force }
$files = 'kernel.efi', 'emu.exe', 'disk.img', 'run.cmd', 'run-qemu.ps1', 'README.md' | ForEach-Object { Join-Path $release $_ }
Compress-Archive -Path $files -DestinationPath $zip

Get-Item $zip | Select-Object Name, @{n='MB';e={[math]::Round($_.Length/1MB,2)}} | Format-Table -AutoSize
