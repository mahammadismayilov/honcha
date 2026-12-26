param(
    [switch]$SkipTests,
    [ValidateSet('release', 'release-fast')]
    [string]$Profile = 'release'
)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
$targetDir = Join-Path 'target' $Profile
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
    # unless HONCHA_INTERACTIVE_TESTS=1 (real desktop only; CI has none).
    # Installer excluded: it has no tests, and its test binary would embed
    # payload/Honcha.exe, which is only staged later in this script.
    cargo test --workspace --exclude honcha-installer --locked
    if ($LASTEXITCODE -ne 0) { throw 'Tests failed.' }
}
cargo build --profile $Profile --locked
if ($LASTEXITCODE -ne 0) { throw 'Build failed.' }
cargo build --profile $Profile --locked -p honcha --bin honcha-cli
if ($LASTEXITCODE -ne 0) { throw 'CLI build failed.' }
# Validate the executable's resource, rather than trusting a source manifest.
$mt = Get-ChildItem (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin\*\x64\mt.exe') | Sort-Object FullName -Descending | Select-Object -First 1
if (-not $mt) { throw 'Windows SDK manifest tool mt.exe was not found.' }
$binary = (Resolve-Path (Join-Path $targetDir 'honcha.exe')).Path
$manifestOutput = Join-Path $env:TEMP ('honcha-manifest-' + [guid]::NewGuid() + '.xml')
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
Copy-Item (Join-Path $targetDir 'honcha.exe') dist\Honcha.exe
Copy-Item (Join-Path $targetDir 'honcha-cli.exe') dist\honcha-cli.exe
Copy-Item README.md, LICENSE, THIRD_PARTY.md dist
Copy-Item LICENSES dist -Recurse -Force
Compress-Archive -Path dist\Honcha.exe, dist\honcha-cli.exe, dist\README.md, dist\LICENSE, dist\THIRD_PARTY.md, dist\LICENSES -DestinationPath dist\Honcha-windows-x64.zip -Force
# Custom installer: stage a raw-deflate compressed app payload, then build the
# Rune setup binary (apps/installer inflates it at install time).
$payloadDir = Join-Path (Get-Location) 'apps\installer\payload'
New-Item -ItemType Directory -Force $payloadDir | Out-Null
function Compress-Payload([string]$SourcePath, [string]$Destination) {
    $sourceStream = [System.IO.File]::OpenRead($SourcePath)
    try {
        $destStream = [System.IO.File]::Create($Destination)
        try {
            $deflate = [System.IO.Compression.DeflateStream]::new($destStream, [System.IO.Compression.CompressionLevel]::Optimal, $true)
            try { $sourceStream.CopyTo($deflate) } finally { $deflate.Dispose() }
        } finally { $destStream.Dispose() }
    } finally { $sourceStream.Dispose() }
}
Remove-Item (Join-Path $payloadDir 'Honcha.exe'), (Join-Path $payloadDir 'honcha-cli.exe') -ErrorAction SilentlyContinue
Compress-Payload (Resolve-Path (Join-Path $targetDir 'honcha.exe')).Path (Join-Path $payloadDir 'Honcha.exe.deflate')
Compress-Payload (Resolve-Path (Join-Path $targetDir 'honcha-cli.exe')).Path (Join-Path $payloadDir 'honcha-cli.exe.deflate')
cargo build --profile $Profile --locked -p honcha-installer
if ($LASTEXITCODE -ne 0) { throw 'Installer build failed.' }
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches.Groups[1].Value
Copy-Item (Join-Path $targetDir 'honcha-setup.exe') "dist\Honcha-Setup-$version.exe"
& ./scripts/test-windows-package.ps1 -Archive dist\Honcha-windows-x64.zip
Get-FileHash dist\Honcha-windows-x64.zip -Algorithm SHA256
Write-Host 'Built dist\Honcha-windows-x64.zip. Extract the ZIP and run Honcha.exe.'
