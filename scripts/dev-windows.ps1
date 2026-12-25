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
Write-Host "Glass tuning file: $tuningPath"
Write-Host 'Edit the JSON and save; running glass updates in ~120 ms.'
Write-Host "Quick tweak: `"$cli`" glass set dark.veil 0.62"
Write-Host "Also: `"$cli`" glass show | get <key> | reset"
Write-Host 'Keys: dark.* / light.* (tint, tint_amount, veil, frost, bevel, depth, dispersion, magnification, shadow, rim, light_angle, outline, outline_alpha, highlight, highlight_alpha) plus section_switch/toast/lightbox dark/light frost and veil.'
