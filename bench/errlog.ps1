# Lance un prototype quelques secondes et montre ce qu'il écrit sur stderr.
param(
    [Parameter(Mandatory)] [string] $Exe,
    [int] $Wait = 7,
    [string[]] $Urls = @(),
    [hashtable] $Vars = @{}
)
$outDir = Join-Path $PSScriptRoot 'out'
New-Item -ItemType Directory -Force $outDir | Out-Null
$log = Join-Path $outDir "$Exe-stderr.log"
if (Test-Path $log) { Clear-Content $log }
$env:VELA_MUTE = '1'
foreach ($key in $Vars.Keys) { Set-Item "env:$key" $Vars[$key] }
$path = Join-Path $PSScriptRoot "..\target\release\$Exe.exe"
$arguments = @{ FilePath = $path; RedirectStandardError = $log; PassThru = $true }
if ($Urls.Count -gt 0) { $arguments.ArgumentList = $Urls }
$proc = Start-Process @arguments
Start-Sleep -Seconds $Wait
taskkill /PID $proc.Id /T /F | Out-Null
# Les processus enfants de Chromium survivent parfois à leur parent.
Get-Process $Exe -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Get-Content $log | Where-Object { $_ -notmatch 'external_registry_loader' } |
    ForEach-Object { if ($_.Length -gt 330) { $_.Substring(0, 330) } else { $_ } }
