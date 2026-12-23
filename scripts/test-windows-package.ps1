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
    # Start-Process -Wait: plain '&' does not wait for GUI-subsystem exes and
    # leaves $LASTEXITCODE empty, which made this check throw while the app ran.
    $proc = Start-Process -FilePath $app.FullName -ArgumentList '--snap', $snap -Wait -PassThru
    if ($proc.ExitCode -ne 0) { throw "The packaged app failed its headless first render (exit $($proc.ExitCode))." }
    if (-not (Test-Path $snap) -or (Get-Item $snap).Length -eq 0) {
        throw 'The packaged app exited without producing a first-render snapshot.'
    }
    Write-Host 'PASS: extracted package renders its native UI headlessly.'
} finally {
    $env:OPENCOPPER_DATA_DIR = $oldDataDir
    # Best-effort cleanup: the just-exited app exe can stay locked briefly
    # (antivirus scan / lazy close), and leftover temp must not fail the check.
    for ($i = 0; $i -lt 10 -and (Test-Path $sandbox); $i++) {
        try { Remove-Item $sandbox -Recurse -Force -ErrorAction Stop }
        catch { Start-Sleep -Milliseconds 500 }
    }
}
