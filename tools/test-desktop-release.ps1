# SPDX-License-Identifier: GPL-3.0-only
# Run on a Windows desktop with Explorer. This test opens the default browser.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$PlayerDirectory,
    [string]$Python = 'python'
)
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path -LiteralPath (Join-Path $PlayerDirectory 'BT-Haptics.exe')).ProviderPath
if (Get-Process -Name 'BT-Haptics' -ErrorAction SilentlyContinue) {
    throw 'An instance is already running. No desktop tests were started.'
}
$priorData = $env:BT_HAPTICS_DATA_DIR
$priorTray = $env:BT_HAPTICS_TEST_TRAY
$failed = @()
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $env:BT_HAPTICS_DATA_DIR = Join-Path $PWD ('artifacts/tray-' + [guid]::NewGuid().ToString('N'))
    $env:BT_HAPTICS_TEST_TRAY = '1'
    dotnet test tests/BT-Haptics.Web.Tests -c Release --filter 'FullyQualifiedName~DesktopTrayTests'
    if ($LASTEXITCODE) { $failed += 'Explorer tray lifecycle' }
    & $Python tests/e2e/desktop_launcher.py $exe
    if ($LASTEXITCODE) { $failed += 'cold start and default browser' }
    & $Python tests/e2e/desktop_launcher.py $exe --startup
    if ($LASTEXITCODE) { $failed += 'login and reactivation' }
    if ($failed.Count) { throw ('Desktop checks failed: ' + ($failed -join ', ')) }
} finally {
    $env:BT_HAPTICS_DATA_DIR = $priorData
    $env:BT_HAPTICS_TEST_TRAY = $priorTray
    Pop-Location
}
