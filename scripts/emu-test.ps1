param(
    [string[]]$Commands = @('ls'),
    [int]$BootSeconds = 6,
    [int]$StepSeconds = 4
)
$root = Split-Path -Parent $PSScriptRoot
$psi = New-Object Diagnostics.ProcessStartInfo
$psi.FileName = Join-Path $root 'target\release\emu.exe'
$psi.Arguments = "--boot `"$root\target\x86_64-unknown-uefi\release\kernel.efi`" --disk `"$root\disk.img`" --headless"
$psi.WorkingDirectory = $root
$psi.RedirectStandardInput = $true
$psi.RedirectStandardOutput = $true
$psi.RedirectStandardError = $true
$psi.UseShellExecute = $false
$process = [Diagnostics.Process]::Start($psi)
$output = New-Object Text.StringBuilder
$reader = $process.StandardOutput
$task = $null
function Drain([int]$seconds) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
        if ($null -eq $script:task) { $script:task = $reader.ReadAsync((New-Object char[] 1), 0, 1) }
        Start-Sleep -Milliseconds 50
        break
    }
}
$buffer = New-Object char[] 4096
$pending = $reader.ReadAsync($buffer, 0, $buffer.Length)
function Pump([int]$seconds) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
        if ($script:pending.IsCompleted) {
            $count = $script:pending.Result
            if ($count -le 0) { return }
            [void]$output.Append($buffer, 0, $count)
            $script:pending = $reader.ReadAsync($buffer, 0, $buffer.Length)
        } else { Start-Sleep -Milliseconds 100 }
    }
}
Pump $BootSeconds
foreach ($command in $Commands) {
    $process.StandardInput.Write($command + "`n")
    $process.StandardInput.Flush()
    $waited = 0
    $expected = ([regex]::Matches($output.ToString(), 'tinyos> ')).Count + 1
    while ($waited -lt 90 -and ([regex]::Matches($output.ToString(), 'tinyos> ')).Count -lt $expected) {
        Pump 1
        $waited++
    }
}
if (-not $process.HasExited) { $process.Kill() }
$output.ToString()
