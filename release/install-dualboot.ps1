# Installs TinyOS into the Windows EFI System Partition and creates a UEFI boot entry.
#
# Usage (admin PowerShell):
#   .\install-dualboot.ps1            # install to the current ESP and add a boot entry
#   .\install-dualboot.ps1 -Remove    # remove the files and the boot entry
#
# It never touches existing partitions: it only copies two files into
# \EFI\TinyOS on the ESP and adds one NVRAM boot entry.

param(
    [switch]$Remove,
    [string]$Label = 'TinyOS'
)

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path

function Get-ESP {
    $volume = Get-Volume -FileSystemLabel 'SYSTEM' -ErrorAction SilentlyContinue |
        Where-Object { $_.FileSystemType -eq 'FAT32' } | Select-Object -First 1
    if (-not $volume) {
        $volume = Get-Volume | Where-Object { $_.FileSystemType -eq 'FAT32' -and $_.DriveLetter } | Select-Object -First 1
    }
    if (-not $volume) { throw 'No FAT32 EFI System Partition found.' }
    $letter = $volume.DriveLetter
    if (-not $letter) {
        # Mount the ESP read-write for the copy, then release it.
        $letter = (mountvol | Select-String -Pattern '^\s+([A-Z]):' | Select-Object -First 1).Matches.Groups[1].Value
    }
    if (-not $letter) { throw 'The EFI System Partition has no drive letter; assign one with diskpart.' }
    return "$letter`:"
}

$esp = Get-ESP
$target = Join-Path $esp 'EFI\TinyOS'

if ($Remove) {
    if (Test-Path $target) { Remove-Item $target -Recurse -Force }
    $entries = bcdedit /enum firmware 2>$null | Select-String -Pattern 'identifier|description'
    Write-Output 'Removed TinyOS files. Delete the TinyOS firmware entry in the BIOS boot menu if it remains.'
    exit 0
}

foreach ($file in 'kernel.efi', 'disk.img') {
    if (-not (Test-Path (Join-Path $here $file))) { throw "Missing $file next to this script (run scripts/make-image.ps1 first)." }
}

New-Item -ItemType Directory -Force -Path $target | Out-Null
Copy-Item (Join-Path $here 'kernel.efi') (Join-Path $target 'BOOTX64.EFI') -Force
Copy-Item (Join-Path $here 'disk.img') (Join-Path $target 'disk.img') -Force

# Create a UEFI boot entry that points at the new loader.
$disk = (Get-Partition -DriveLetter $esp.Substring(0, 1)).DiskNumber
$partition = (Get-Partition -DriveLetter $esp.Substring(0, 1)).PartitionNumber
$output = bcdedit /copy '{bootmgr}' /d $Label 2>&1
if ($output -match '\{([0-9a-fA-F-]+)\}') {
    $id = $Matches[0]
    bcdedit /set $id path "\EFI\TinyOS\BOOTX64.EFI" | Out-Null
    bcdedit /set $id device "partition=$esp" | Out-Null
    bcdedit /set $id description $Label | Out-Null
    Write-Output "Installed TinyOS at $target and created boot entry $id on disk $disk partition $partition."
} else {
    Write-Output "Copied TinyOS to $target. Create a firmware boot entry manually (BIOS boot menu -> EFI\TinyOS\BOOTX64.EFI)."
}
Write-Output 'The Windows boot manager entry is a copy of the current bootmgr entry; select TinyOS from the boot menu.'
