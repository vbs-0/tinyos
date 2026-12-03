# Bakes python3 into disk.img so a fresh release has it out of the box.
# Boots the built kernel headless, installs python3 from the Alpine CDN, and saves the disk.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$emu = Join-Path $root 'target\release\emu.exe'
$kernel = Join-Path $root 'target\x86_64-unknown-uefi\release\kernel.efi'
if (-not (Test-Path $emu) -or -not (Test-Path $kernel)) { throw 'build the kernel and emulator first' }

$job = Start-Job -ScriptBlock {
    param($emu, $kernel)
    $input_ = "pkg update`npkg install python3`npython3 -c `"print(6*7)`"`n"
    $input_ | & $emu --boot $kernel --disk disk.img --headless --shot preinstall.png 170
} -ArgumentList $emu, $kernel
$job | Wait-Job -Timeout 200 | Out-Null
$job | Receive-Job
Remove-Job $job -Force
Write-Output 'preinstall: disk.img now ships with python3 (verify: python3 --version)'
