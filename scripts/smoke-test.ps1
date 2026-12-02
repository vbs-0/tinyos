$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

Write-Output '== build =='
$ErrorActionPreference = 'Continue'
$env:Path = "C:\mingw64\bin;$env:Path"
cargo +stable-x86_64-pc-windows-gnu build -p kernel --release --target x86_64-unknown-uefi 2>&1 | Out-Null
cargo +stable-x86_64-pc-windows-gnu build -p emu --release 2>&1 | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'kernel build failed' }
& (Join-Path $PSScriptRoot 'make-disk.ps1') 2>&1 | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'user build failed' }
$ErrorActionPreference = 'Stop'
Copy-Item 'target\x86_64-unknown-uefi\release\kernel.efi' 'esp\EFI\BOOT\BOOTX64.EFI' -Force

Write-Output '== boot =='
$log = & (Join-Path $PSScriptRoot 'shell-test.ps1') -Log 'smoke.log' -Commands @(
    'ls',
    'cat /README',
    'ps',
    'pkg install hello',
    'ls /bin',
    'pkg remove hello',
    'cat',
    'fetch dl-cdn.alpinelinux.org/alpine/latest-stable/releases/x86_64/latest-releases.yaml',
    'fetch example.invalid/x',
    'pkg update',
    'pkg search busybox-static',
    'pkg install busybox-static',
    'ls /bin',
    'echo hello from busybox',
    'seq 1 5',
    'expr 6 * 7',
    'wc -c /bin/busybox.static',
    'sha256sum /etc/motd',
    'false',
    'pkg remove busybox-static',
    'echo gone',
    'pkg install nosuchpkgxyz'
) | Out-String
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
    'shell ls'               = 'README'
    'shell cat'              = 'TinyOS ramfs'
    'shell ps'               = 'PID  STATE  NAME'
    'pkg install'            = '[pkg] installed'
    'pkg overlay'            = 'hello'
    'pkg remove'             = '[pkg] removed'
    'cat usage'              = 'cat: usage: cat <file>'
    'fetch (internet)'       = 'HTTP 200, '
    'fetch bad host'         = 'fetch: failed'
    'pkg update (Alpine)'    = '[pkg] index loaded: '
    'pkg search (Alpine)'    = 'busybox-static '
    'apk sha1 verified'      = 'apk: control sha1 verified'
    'apk extracted'          = 'apk: installed 1 files, 1038696 bytes'
    'apk file in /bin'       = 'busybox.static'
    'apk unknown package'    = '[pkg] no such package'
    'exec busybox echo'      = 'hello from busybox'
    'exec busybox seq'       = '4' + [char]13 + [char]10 + '5'
    'exec busybox expr'      = '42'
    'exec busybox wc'        = '1038696 /bin/busybox.static'
    'exec busybox sha256'    = '66084d98bad54a4d28cee898929200a65fe53b419be74ce2e6f39b7d2ca4fc0a'
    'exec exit status'       = '[exit 1]'
    'no busybox after remove' = 'echo: command not found'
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

Write-Output '== tinyos emulator (no QEMU) =='
$emuLog = & (Join-Path $PSScriptRoot 'emu-test.ps1') -Commands @('ls', 'pkg update', 'pkg install busybox-static', 'echo hello from the emulator', 'pkg remove busybox-static') | Out-String
$emuChecks = [ordered]@{
    'emu direct boot'      = 'TinyOS kernel (direct boot)'
    'emu APIC timer'       = 'timer: 100 Hz on vector 32'
    'emu paravirt disk'    = 'elf: entering user program'
    'emu ring-3 shell'     = 'TinyOS user shell'
    'emu shell ls'         = 'README'
    'emu pkg update'       = '[pkg] index loaded: '
    'emu apk sha1'         = 'apk: control sha1 verified'
    'emu busybox exec'     = 'hello from the emulator'
    'emu proc meminfo'     = 'MemTotal: '
    'emu proc version'     = 'Linux version 6.0.0-tinyos'
    'emu dependencies'     = 'apk: libncursesw'
    'emu dynamic exec'     = 'GNU nano, version'
}
foreach ($name in $emuChecks.Keys) {
    if ($emuLog.Contains($emuChecks[$name])) {
        Write-Output ("PASS  {0}" -f $name)
    } else {
        Write-Output ("FAIL  {0} (missing: {1})" -f $name, $emuChecks[$name])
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








