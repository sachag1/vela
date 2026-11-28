# Lance un prototype, attend, photographie SA fenêtre seulement (pas le reste
# de l'écran), puis l'arrête sauf si -Keep.
#   .\shot.ps1 -Exe vela-wv2 -Out wv2.png -Wait 6 -Urls https://example.com/
param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $Out,
    [int] $Wait = 6,
    [string[]] $Urls = @(),
    [hashtable] $Vars = @{},
    [switch] $Keep,
    [switch] $Tree,
    [int] $AttachPid = 0
)

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class VelaShot {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out RECT r, int s);
}
'@
[void][VelaShot]::SetProcessDPIAware()

$outDir = Join-Path $PSScriptRoot 'out'
New-Item -ItemType Directory -Force $outDir | Out-Null
$trace = Join-Path $outDir ("trace-" + [IO.Path]::GetFileNameWithoutExtension($Out) + ".log")

if ($AttachPid -gt 0) {
    $proc = Get-Process -Id $AttachPid
} else {
    Remove-Item $trace -ErrorAction SilentlyContinue
    $env:VELA_TRACE = $trace
    $env:VELA_MUTE = '1'
    foreach ($key in $Vars.Keys) { Set-Item "env:$key" $Vars[$key] }
    $path = Join-Path $PSScriptRoot "..\target\release\$Exe.exe"
    if ($Urls.Count -gt 0) { $proc = Start-Process $path -ArgumentList $Urls -PassThru }
    else { $proc = Start-Process $path -PassThru }
    Start-Sleep -Seconds $Wait
    $proc.Refresh()
}

if ($proc.HasExited) { "PROCESSUS TERMINE, code $($proc.ExitCode)"; if (Test-Path $trace) { Get-Content $trace }; exit 1 }
$hwnd = $proc.MainWindowHandle
if ($hwnd -eq [IntPtr]::Zero) { "PAS DE FENETRE"; exit 1 }
[void][VelaShot]::SetForegroundWindow($hwnd)
Start-Sleep -Milliseconds 400
$r = New-Object VelaShot+RECT
# Le rectangle réel, sans l'ombre invisible de la fenêtre.
if ([VelaShot]::DwmGetWindowAttribute($hwnd, 9, [ref]$r, 16) -ne 0) { [void][VelaShot]::GetWindowRect($hwnd, [ref]$r) }
$w = $r.R - $r.L; $h = $r.B - $r.T
$bmp = New-Object System.Drawing.Bitmap $w, $h
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($r.L, $r.T, 0, 0, (New-Object System.Drawing.Size $w, $h))
$file = Join-Path $outDir $Out
$bmp.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
"capture: $file (${w}x${h}) pid=$($proc.Id)"
if (Test-Path $trace) { Get-Content $trace }
if ($Tree) { & (Join-Path $PSScriptRoot 'children.ps1') -ProcessId $proc.Id }
if (-not $Keep) {
    taskkill /PID $proc.Id /T /F | Out-Null
    # Les processus enfants de Chromium survivent parfois à leur parent.
    Get-Process $Exe -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
}
