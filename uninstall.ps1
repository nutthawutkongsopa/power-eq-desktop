# Power EQ uninstaller (Windows):
#   irm https://raw.githubusercontent.com/nutthawutkongsopa/power-eq-desktop/main/uninstall.ps1 | iex
# or from Settings > Apps > Installed apps > Power EQ > Uninstall (install.ps1 puts this file next
# to the program and registers it there).
# Undoes install.ps1: stops Power EQ, removes the program folder, the Start-menu shortcut, the PATH
# entry and the Settings > Apps entry. Settings and your presets are kept unless you pass -Purge;
# -DryRun only lists the steps:
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/nutthawutkongsopa/power-eq-desktop/main/uninstall.ps1))) -Purge
# -FromSettings: run by Settings in its own console window, so wait for a key before it closes.
param([switch]$Purge, [switch]$DryRun, [switch]$FromSettings)
$ErrorActionPreference = 'Stop'

$Dir = Join-Path $env:LOCALAPPDATA 'Programs\Power EQ'
$Exe = Join-Path $Dir 'power-eq.exe'
$Lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Power EQ.lnk'
$Config = Join-Path $env:APPDATA 'power-eq'
$Key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\PowerEQ'
# This file may sit in $Dir: don't hold the folder open while removing it.
Set-Location $env:TEMP
if ($FromSettings) { trap { Write-Host "Uninstall failed: $_" -ForegroundColor Red; Read-Host 'Press Enter to close'; exit 1 } }

function Say($m) { Write-Host "==> $m" -ForegroundColor Cyan }
function Step($what, [scriptblock]$do) { if ($DryRun) { Write-Host "would: $what" } else { Say $what; & $do } }

$installed = Get-Process power-eq -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $Exe }
if ($installed) {
    Step 'Stopping Power EQ' {
        # --quit reaches whichever copy is running and lets it close its audio streams cleanly.
        Start-Process $Exe -ArgumentList '--quit' -Wait
        for ($i = 0; $i -lt 20 -and (Get-Process -Id $installed.Id -ErrorAction SilentlyContinue); $i++) { Start-Sleep -Milliseconds 250 }
        # Still running (another copy took the message, or it hung): stop only the installed one.
        $installed | Get-Process -ErrorAction SilentlyContinue | Stop-Process -Force
    }
}

if (Test-Path $Dir) { Step "Removing $Dir" { Remove-Item $Dir -Recurse -Force } }
if (Test-Path $Lnk) { Step "Removing the Start-menu shortcut" { Remove-Item $Lnk -Force } }
if (Test-Path $Key) { Step "Removing Power EQ from Settings > Apps" { Remove-Item $Key -Recurse -Force } }

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User'); if (-not $userPath) { $userPath = '' }
$parts = $userPath -split ';'
if ($parts -contains $Dir) {
    Step "Removing $Dir from your PATH" {
        [Environment]::SetEnvironmentVariable('Path', (($parts | Where-Object { $_ -ne $Dir }) -join ';'), 'User')
    }
}

if (Test-Path $Config) {
    if ($Purge) { Step "Removing settings and presets in $Config" { Remove-Item $Config -Recurse -Force } }
    else { Say "Kept your settings and presets in $Config (run with -Purge to remove them)" }
}

if (-not $DryRun) { Say 'Power EQ is uninstalled.' }
# Apps still play into CABLE Input, which nobody reads now: without this step there's no sound.
Write-Host ''
Write-Host 'If "CABLE Input" is your default playback device, switch it back to your speakers or headphones' -ForegroundColor Yellow
Write-Host '(Sound settings), or you will hear nothing. VB-Audio Virtual Cable stays installed; remove it from' -ForegroundColor Yellow
Write-Host 'its own setup if you no longer need it.' -ForegroundColor Yellow
if ($FromSettings) { Write-Host ''; Read-Host 'Press Enter to close' | Out-Null }
