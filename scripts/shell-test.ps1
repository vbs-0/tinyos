param(
    [string[]]$Commands = @('ls'),
    [string]$Log = 'shell.log',
    [int]$Port = 5555,
    [string]$Screenshot = ''
)
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
Get-Process qemu-system-x86_64 -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 500
if (Test-Path $Log) { Remove-Item $Log -Force }
$qemu = 'C:\Program Files\qemu\qemu-system-x86_64.exe'
$firmware = Join-Path $root 'edk2-code.fd'
if (-not (Test-Path $firmware)) { Copy-Item 'C:\Program Files\qemu\share\edk2-x86_64-code.fd' $firmware }
$argLine = "-machine q35 -m 256 -drive if=pflash,format=raw,readonly=on,file=$firmware -drive if=pflash,format=raw,file=$root\edk2-vars.fd -drive format=raw,file=fat:rw:$root\esp -drive file=$root\disk.img,format=raw,if=none,id=disk0 -device virtio-blk-pci,drive=disk0,disable-modern=on -device virtio-keyboard-pci -netdev user,id=n0 -device virtio-net-pci,netdev=n0,disable-legacy=on -chardev socket,id=s0,host=127.0.0.1,port=$Port,server=on,wait=off,logfile=$root\$Log -serial chardev:s0 -monitor tcp:127.0.0.1:5556,server=on,wait=off -display none"
$proc = Start-Process -FilePath $qemu -ArgumentList $argLine -WindowStyle Hidden -PassThru

function ReadLog {
    if (-not (Test-Path $Log)) { return '' }
    try {
        $fs = [IO.File]::Open((Join-Path $root $Log), 'Open', 'Read', 'ReadWrite')
        $reader = New-Object IO.StreamReader($fs)
        $text = $reader.ReadToEnd()
        $reader.Close()
        return $text
    } catch { return '' }
}
function Prompts { ([regex]::Matches((ReadLog), 'tinyos> ')).Count }
function WaitPrompts([int]$count, [int]$seconds) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
        if ((Prompts) -ge $count) { return $true }
        Start-Sleep -Milliseconds 200
    }
    return $false
}

try {
    if (-not (WaitPrompts 1 60)) { throw 'shell prompt never appeared' }
    $client = New-Object Net.Sockets.TcpClient('127.0.0.1', $Port)
    $stream = $client.GetStream()
    $expected = 1
    foreach ($command in $Commands) {
        $bytes = [Text.Encoding]::ASCII.GetBytes($command + "`n")
        $stream.Write($bytes, 0, $bytes.Length)
        $expected++
        if (-not (WaitPrompts $expected 60)) { throw "no prompt after '$command'" }
    }
    $client.Close()
    if ($Screenshot) {
        Start-Sleep -Seconds 2
        $monitor = New-Object Net.Sockets.TcpClient('127.0.0.1', 5556)
        $mstream = $monitor.GetStream()
        $shot = [Text.Encoding]::ASCII.GetBytes("screendump $((Join-Path $root $Screenshot).Replace('\','/')) -f png`n")
        $mstream.Write($shot, 0, $shot.Length)
        Start-Sleep -Seconds 2
        $monitor.Close()
    }
} finally {
    Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
}
ReadLog

