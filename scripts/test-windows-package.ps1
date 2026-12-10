param([string]$Archive = 'dist\OpenCopper-windows-x64.zip')
$ErrorActionPreference = 'Stop'
$sandbox = Join-Path $env:TEMP ('opencopper-package-check-' + [guid]::NewGuid())
$oldDataDir = $env:OPENCOPPER_DATA_DIR
try {
    Expand-Archive -LiteralPath $Archive -DestinationPath $sandbox
    $app = Get-ChildItem $sandbox -Recurse -Filter OpenCopper.exe | Select-Object -First 1
    if (-not $app) { throw 'The package is missing OpenCopper.exe.' }
    $env:OPENCOPPER_DATA_DIR = Join-Path $sandbox 'disposable-notes'
    $snap = Join-Path $sandbox 'first-render.png'
    # Headless first-render check: Rune's tooling renders the real UI to PNG
    # with no display server, from the extracted package alone.
    & $app.FullName --snap $snap
    if ($LASTEXITCODE -ne 0) { throw "The packaged app failed its headless first render (exit $LASTEXITCODE)." }
    if (-not (Test-Path $snap) -or (Get-Item $snap).Length -eq 0) {
        throw 'The packaged app exited without producing a first-render snapshot.'
    }
    Write-Host 'PASS: extracted package renders its native UI headlessly.'
} finally {
    $env:OPENCOPPER_DATA_DIR = $oldDataDir
    if (Test-Path $sandbox) { Remove-Item $sandbox -Recurse -Force }
}
