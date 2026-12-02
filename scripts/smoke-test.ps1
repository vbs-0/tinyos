$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

Write-Output '== build =='
$ErrorActionPreference = 'Continue'
$env:Path = "C:\mingw64\bin;$env:Path"
cargo +stable-x86_64-pc-windows-gnu build -p kernel --release --target x86_64-unknown-uefi 2>&1 | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'kernel build failed' }
& (Join-Path $PSScriptRoot 'make-disk.ps1') 2>&1 | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'user build failed' }
$ErrorActionPreference = 'Stop'
Copy-Item 'target\x86_64-unknown-uefi\release\kernel.efi' 'esp\EFI\BOOT\BOOTX64.EFI' -Force

Write-Output '== boot =='
Get-Process qemu-system-x86_64 -ErrorAction SilentlyContinue | Stop-Process -Force
if (Test-Path 'smoke.log') { Remove-Item 'smoke.log' -Force }
$qemu = 'C:\Program Files\qemu\qemu-system-x86_64.exe'
$firmware = Join-Path $root 'edk2-code.fd'
if (-not (Test-Path $firmware)) { Copy-Item 'C:\Program Files\qemu\share\edk2-x86_64-code.fd' $firmware }
$argLine = "-machine q35 -m 256 -drive if=pflash,format=raw,readonly=on,file=$firmware -drive if=pflash,format=raw,file=$root\edk2-vars.fd -drive format=raw,file=fat:rw:$root\esp -drive file=$root\disk.img,format=raw,if=none,id=disk0 -device virtio-blk-pci,drive=disk0,disable-modern=on -device virtio-keyboard-pci -serial file:$root\smoke.log -netdev user,id=n0 -device virtio-net-pci,netdev=n0,disable-legacy=on -display none"
Start-Process -FilePath $qemu -ArgumentList $argLine -WindowStyle Hidden
Start-Sleep -Seconds 25
Get-Process qemu-system-x86_64 -ErrorAction SilentlyContinue | Stop-Process -Force

if (-not (Test-Path 'smoke.log')) { throw 'no serial log produced' }
$log = Get-Content 'smoke.log' -Raw

$checks = [ordered]@{
    'boot services exited'   = 'boot services exited'
    'frame allocator'        = 'self-test: allocated 1000 frames, distinct=yes'
    'page tables'            = 'paging: enabled'
    'IDT'                    = 'idt: loaded 256 vectors'
    'APIC timer'             = 'timer: 100 Hz on vector 32'
    'GOP framebuffer'        = 'fb: 1280x800'
    'virtio block read'      = 'ascii: TINYOS'
    'ELF loader'             = 'elf: entering user program'
    'ring-3 shell'           = 'TinyOS user shell'
    'virtio keyboard'        = 'virtio-input: modern ready'
    'net DHCP'               = 'net: dhcp configured 10.0.2.15'
    'net DNS'                = 'net: dns dl-cdn.alpinelinux.org = '
    'net HTTP (internet)'    = 'net: http HTTP/1.1 200 OK'
    'shell prompt'           = 'tinyos>'
}

$failed = 0
foreach ($name in $checks.Keys) {
    if ($log.Contains($checks[$name])) {
        Write-Output ("PASS  {0}" -f $name)
    } else {
        Write-Output ("FAIL  {0} (missing: {1})" -f $name, $checks[$name])
        $failed++
    }
}

Write-Output '== emulator =='
& 'target\release\emu.exe' --whpx
if ($LASTEXITCODE -ne 0) { $failed++ }

if ($failed -gt 0) {
    Write-Output ("SMOKE TEST FAILED ({0} checks)" -f $failed)
    exit 1
}
Write-Output 'SMOKE TEST PASSED'


