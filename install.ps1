# Power EQ installer (Windows x64):
#   irm https://raw.githubusercontent.com/nutthawutkongsopa/power-eq-desktop/main/install.ps1 | iex
# Installs the latest release for the current user (no admin) and starts it.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # Invoke-WebRequest is much slower with the progress bar

$Repo = 'nutthawutkongsopa/power-eq-desktop'
$Dir = Join-Path $env:LOCALAPPDATA 'Programs\Power EQ'
$Exe = Join-Path $Dir 'power-eq.exe'

function Say($m) { Write-Host "==> $m" -ForegroundColor Cyan }

if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw "Only x64 builds are published (this is $env:PROCESSOR_ARCHITECTURE)." }

$tmp = Join-Path $env:TEMP ("power-eq-" + [guid]::NewGuid())
New-Item -ItemType Directory $tmp | Out-Null
try {
    $url = "https://github.com/$Repo/releases/latest/download/power-eq-windows-x86_64.zip"
    Say "Downloading $url"
    Invoke-WebRequest $url -OutFile "$tmp\power-eq.zip" -UseBasicParsing
    Expand-Archive "$tmp\power-eq.zip" $tmp -Force

    # A running copy holds the exe open: ask it to quit, then replace it.
    if (Get-Process power-eq -ErrorAction SilentlyContinue) {
        Say 'Stopping the running Power EQ'
        Start-Process "$tmp\power-eq.exe" -ArgumentList '--quit' -Wait
        for ($i = 0; $i -lt 20 -and (Get-Process power-eq -ErrorAction SilentlyContinue); $i++) { Start-Sleep -Milliseconds 250 }
        Get-Process power-eq -ErrorAction SilentlyContinue | Stop-Process -Force
    }

    Say "Installing to $Dir"
    New-Item -ItemType Directory $Dir -Force | Out-Null
    Copy-Item "$tmp\power-eq.exe", "$tmp\power-eq.ico" $Dir -Force
} finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

# Start menu shortcut.
$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Power EQ.lnk'
$sc = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
$sc.TargetPath = $Exe
$sc.WorkingDirectory = $Dir
$sc.IconLocation = (Join-Path $Dir 'power-eq.ico')
$sc.Description = 'System-wide equalizer'
$sc.Save()

# `power-eq` from a terminal: add the folder to the user PATH once.
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User'); if (-not $userPath) { $userPath = '' }
if (($userPath -split ';') -notcontains $Dir) {
    [Environment]::SetEnvironmentVariable('Path', (($userPath.TrimEnd(';'), $Dir) -join ';').TrimStart(';'), 'User')
    Say "Added $Dir to your PATH (open a new terminal to use 'power-eq')"
}

# Power EQ needs VB-Audio Virtual Cable; it's a driver, so it isn't installed from here.
if (-not (Get-CimInstance Win32_SoundDevice | Where-Object { $_.Name -like '*VB-Audio*' })) {
    Write-Host ''
    Write-Host 'VB-Audio Virtual Cable is not installed. Power EQ needs it:' -ForegroundColor Yellow
    Write-Host '  1. Install it from https://vb-audio.com/Cable/ (run the setup as administrator, then restart).' -ForegroundColor Yellow
    Write-Host '  2. Set "CABLE Input" as the default playback device in Sound settings.' -ForegroundColor Yellow
    Write-Host ''
}

Say 'Starting Power EQ'
Start-Process $Exe
Say 'Done. Power EQ is in the Start menu and the notification area.'
