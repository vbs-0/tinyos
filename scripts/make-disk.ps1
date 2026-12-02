$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

Push-Location (Join-Path $root 'user')
try {
    $ErrorActionPreference = 'Continue'
    cargo rustc --release --target x86_64-unknown-none -- -C link-arg=-Tlinker.ld -C relocation-model=static -C link-arg=-no-pie
    if ($LASTEXITCODE -ne 0) { throw 'user build failed' }
} finally {
    $ErrorActionPreference = 'Stop'
    Pop-Location
}

$elfPath = Join-Path $root 'user\target\x86_64-unknown-none\release\user'
if (-not (Test-Path $elfPath)) { throw "user ELF missing: $elfPath" }
$elf = [IO.File]::ReadAllBytes($elfPath)

$header = [byte[]]::new(512)
$magic = [Text.Encoding]::ASCII.GetBytes('TINYOS2')
$magic.CopyTo($header, 0)
[BitConverter]::GetBytes([uint64]1).CopyTo($header, 8)
[BitConverter]::GetBytes([uint64]$elf.Length).CopyTo($header, 16)

$sectors = [math]::Ceiling($elf.Length / 512)
$disk = [byte[]]::new(512 * (1 + [int]$sectors))
$header.CopyTo($disk, 0)
$elf.CopyTo($disk, 512)
[IO.File]::WriteAllBytes((Join-Path $root 'disk.img'), $disk)

Write-Output ("disk.img: header + {0} byte ELF ({1} sectors)" -f $elf.Length, $sectors)
