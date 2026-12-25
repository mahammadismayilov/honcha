param(
    [string]$DataDir = "",
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw 'Install Rust from https://rustup.rs, then reopen PowerShell.'
}
if (-not $SkipBuild) {
    Write-Host 'Building dev binary (release-fast profile: no LTO, parallel codegen)...'
    cargo build --profile release-fast --locked -p opencopper-app
    if ($LASTEXITCODE -ne 0) { throw 'App build failed.' }
    cargo build --profile release-fast --locked -p opencopper --bin opencopper-cli
    if ($LASTEXITCODE -ne 0) { throw 'CLI build failed.' }
}
$root = Get-Location
$exe = Join-Path $root 'target\release-fast\opencopper.exe'
$cli = Join-Path $root 'target\release-fast\opencopper-cli.exe'
if (-not (Test-Path $exe)) { throw "Missing $exe. Run without -SkipBuild first." }
if ($DataDir) { $env:OPENCOPPER_DATA_DIR = $DataDir }
if (-not $DataDir -and (Get-Process -Name OpenCopper -ErrorAction SilentlyContinue)) {
    Write-Warning 'OpenCopper is already running; close it or rerun with -DataDir <path> to use a separate dev data directory.'
}
$tuningPath = (& $cli glass path | Select-Object -Last 1).Trim()
Start-Process -FilePath $exe -ArgumentList '--glass-tuner' -WorkingDirectory $root
Write-Host "Glass Tuner window opened. Tuning file: $tuningPath"
Write-Host 'Drag sliders to tune live; values save on release. JSON edits also reload in ~120 ms.'
Write-Host 'Reopen the tuner from the main window right-click menu if you close it.'
Write-Host "CLI tweak without the window: `"$cli`" glass set dark.veil 0.62 | show | get <key> | reset"
