param([switch]$SkipTests)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'Install Rust from https://rustup.rs, then reopen PowerShell.' }
if (-not (Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path $vswhere)) { throw 'Install Visual Studio Build Tools with Desktop development with C++ and the Windows 10/11 SDK.' }
    $installation = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (-not $installation) { throw 'The Visual C++ build tools are missing.' }
    Import-Module (Join-Path $installation 'Common7\Tools\Microsoft.VisualStudio.DevShell.dll')
    Enter-VsDevShell -VsInstallPath $installation -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64'
}
if (-not $SkipTests) {
    # Workspace, not the default member only, so lib and integration tests run
    # too. The interactive windows-panel/windows-capture suites self-skip
    # unless OPENCOPPER_INTERACTIVE_TESTS=1 (real desktop only; CI has none).
    # Installer excluded: it has no tests, and its test binary would embed
    # payload/OpenCopper.exe, which is only staged later in this script.
    cargo test --workspace --exclude opencopper-installer --locked
    if ($LASTEXITCODE -ne 0) { throw 'Tests failed.' }
}
cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw 'Build failed.' }
cargo build --release --locked -p opencopper --bin opencopper-cli
if ($LASTEXITCODE -ne 0) { throw 'CLI build failed.' }
# Validate the executable's resource, rather than trusting a source manifest.
$mt = Get-ChildItem (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin\*\x64\mt.exe') | Sort-Object FullName -Descending | Select-Object -First 1
if (-not $mt) { throw 'Windows SDK manifest tool mt.exe was not found.' }
$binary = (Resolve-Path target\release\opencopper.exe).Path
$manifestOutput = Join-Path $env:TEMP ('opencopper-manifest-' + [guid]::NewGuid() + '.xml')
try {
    & $mt.FullName "-inputresource:$binary;#1" "-out:$manifestOutput"
    if ($LASTEXITCODE -ne 0) { throw 'The executable is missing its application manifest.' }
    [xml]$embedded = Get-Content -Raw $manifestOutput
    $controls = $embedded.SelectSingleNode("//*[local-name()='dependentAssembly']/*[local-name()='assemblyIdentity'][@name='Microsoft.Windows.Common-Controls']")
    if (-not $controls -or $controls.version -ne '6.0.0.0') { throw 'Common Controls v6 dependency is missing; TaskDialogIndirect would fail at startup.' }
} finally {
    Remove-Item $manifestOutput -ErrorAction SilentlyContinue
}
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\release\opencopper.exe dist\OpenCopper.exe
Copy-Item target\release\opencopper-cli.exe dist\opencopper-cli.exe
Copy-Item README.md, LICENSE, THIRD_PARTY.md dist
Copy-Item LICENSES dist -Recurse -Force
Compress-Archive -Path dist\OpenCopper.exe, dist\opencopper-cli.exe, dist\README.md, dist\LICENSE, dist\THIRD_PARTY.md, dist\LICENSES -DestinationPath dist\OpenCopper-windows-x64.zip -Force
# Custom installer: stage the app payload, then build the Rune setup binary.
New-Item -ItemType Directory -Force apps\installer\payload | Out-Null
Copy-Item target\release\opencopper.exe apps\installer\payload\OpenCopper.exe -Force
Copy-Item target\release\opencopper-cli.exe apps\installer\payload\opencopper-cli.exe -Force
cargo build --release --locked -p opencopper-installer
if ($LASTEXITCODE -ne 0) { throw 'Installer build failed.' }
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches.Groups[1].Value
Copy-Item target\release\opencopper-setup.exe "dist\OpenCopper-Setup-$version.exe"
& ./scripts/test-windows-package.ps1 -Archive dist\OpenCopper-windows-x64.zip
Get-FileHash dist\OpenCopper-windows-x64.zip -Algorithm SHA256
Write-Host 'Built dist\OpenCopper-windows-x64.zip. Extract the ZIP and run OpenCopper.exe.'
