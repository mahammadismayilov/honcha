param([string]$Archive = 'dist\OpenCopper-windows-x64.zip')
$ErrorActionPreference = 'Stop'
$sandbox = Join-Path $env:TEMP ('opencopper-package-check-' + [guid]::NewGuid())
$oldDataDir = $env:OPENCOPPER_DATA_DIR
$oldSmoke = $env:OPENCOPPER_SMOKE_TEST
$oldRustLog = $env:RUST_LOG
$process = $null
try {
    Expand-Archive -LiteralPath $Archive -DestinationPath $sandbox
    $app = Get-ChildItem $sandbox -Recurse -Filter OpenCopper.exe | Select-Object -First 1
    $checker = Get-ChildItem $sandbox -Recurse -Filter OpenCopper-Graphics-Check.exe | Select-Object -First 1
    if (-not $app -or -not $checker) { throw 'The package is missing an executable.' }
    Push-Location $app.DirectoryName
    try {
        & $checker.FullName
        if ($LASTEXITCODE -ne 0) { throw 'Packaged DirectWrite / Direct3D / embedded shader check failed.' }
        $env:OPENCOPPER_DATA_DIR = Join-Path $sandbox 'disposable-notes'
        $env:OPENCOPPER_SMOKE_TEST = '1'
        $env:RUST_LOG = 'info'
        $process = Start-Process -FilePath $app.FullName -WorkingDirectory $app.DirectoryName -PassThru
        if (-not $process.WaitForExit(30000)) { throw 'The packaged app did not render and exit within 30 seconds.' }
        $process.Refresh()
        if ($process.ExitCode -ne 0) { throw "The packaged app failed at startup (exit $($process.ExitCode))." }
        $log = Join-Path $env:OPENCOPPER_DATA_DIR 'startup.log'
        if (-not (Test-Path $log) -or -not (Select-String -Path $log -SimpleMatch 'PASS: OpenCopper created and rendered its native window.')) {
            throw 'The app exited without confirming a rendered window.'
        }
        Write-Host 'PASS: extracted package initializes graphics, compiles all 16 shaders, and renders its native UI.'
    } finally {
        Pop-Location
    }
} finally {
    if ($process -and -not $process.HasExited) { Stop-Process -Id $process.Id -Force }
    $env:OPENCOPPER_DATA_DIR = $oldDataDir
    $env:OPENCOPPER_SMOKE_TEST = $oldSmoke
    $env:RUST_LOG = $oldRustLog
    if (Test-Path $sandbox) {
        $diagnostics = Join-Path $sandbox 'disposable-notes\startup.log'
        if (Test-Path $diagnostics) { Get-Content $diagnostics | Write-Host }
        Remove-Item $sandbox -Recurse -Force
    }
}
