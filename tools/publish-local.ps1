# SPDX-License-Identifier: GPL-3.0-only
# Personal desktop build. Does not replace the separate public release workflow.
param(
    [Parameter(Mandatory)][string]$ViiperDll,
    [string]$Version,
    [string]$LocalArtDir,
    [string]$Python = 'python',
    [string]$OutputRoot,
    [switch]$DesktopCandidate,
    [switch]$InstallRoot
)
$ErrorActionPreference = 'Stop'
if ($DesktopCandidate -and $InstallRoot) { throw 'Choose either -DesktopCandidate or -InstallRoot.' }
. "$PSScriptRoot/cargo.ps1"
function Get-LauncherZone([string]$FilePath) {
    $zone = & $check zone ([uri]$FilePath).AbsoluteUri
    if ($LASTEXITCODE) { throw 'File zone check failed.' }
    return [int]$zone
}
if (!$Version) { $Version=$ProductVersion }
if ($Version -cne $ProductVersion) { throw 'Update the Cargo version before packaging.' }
if ($Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[a-zA-Z0-9.-]+)?$') { throw 'Invalid local version' }
foreach ($project in 'engine','padlink') {
    $manifest = Join-Path $ProjectRoot "$project/Cargo.toml"
    $componentVersion = (Select-String -LiteralPath $manifest -Pattern '^version = "([^"]+)"$').Matches.Groups[1].Value
    if ($componentVersion -cne $ProductVersion) { throw "$project version differs from desktop." }
}
$check=Build-WindowsChecks
$source = (Resolve-Path -LiteralPath $ViiperDll).ProviderPath
$allowed = @(
    '6BBB42AD59D633EC48744DBF373DCBFAB323C9A338921BC0CA3D6C92332FB8B3'
)
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..')
try {
    & ./tools/build-engine.ps1
    # A failed contract must stop publication before any existing root launcher is touched.
    & $Python -X utf8 -B tests/test_acceptance_contract.py
    if ($LASTEXITCODE) { throw 'Acceptance-gate self-test failed.' }
    & $Python -X utf8 -B tools/acceptance_contract.py source
    if ($LASTEXITCODE) { throw 'Source contracts failed.' }
    & $Python -X utf8 -B tests/e2e/game_detection_static.py
    if ($LASTEXITCODE) { throw 'Offline game-page regression failed; install the documented Playwright runtime.' }
    $photo = Join-Path $ProjectRoot 'local-art/apex5.png'
    $photoArgs = @()
    if (Test-Path -LiteralPath $photo -PathType Leaf) { $photoArgs = @('--local-photo', $photo) }
    & $Python -X utf8 -B tests/e2e/device_contract_static.py @photoArgs
    if ($LASTEXITCODE) { throw 'Three-view input/device contract failed.' }
    if (!$OutputRoot) { $OutputRoot = Join-Path $PWD 'artifacts' }
    $output = Join-Path ([IO.Path]::GetFullPath($OutputRoot)) "local-$Version"
    $bridge = Join-Path $output 'bridge'
    $player = Join-Path $output 'player'
    Build-PadLink $bridge
    $dll = Join-Path $bridge 'libVIIPER.dll'
    Copy-Item -LiteralPath $source -Destination $dll
    if ((Get-FileHash -LiteralPath $dll).Hash -notin $allowed) { throw 'Expected the Go 1.26.12 rebuilt libVIIPER.dll. See third_party/libviiper/README.md.' }
    $tool = Join-Path $bridge 'KunpengBridge.Preview.exe'
    & $tool --self-test
    if ($LASTEXITCODE) { throw 'Bridge self-test failed' }
    & $tool --probe-library $dll --engine "$PWD/engine/target/release/bt-haptics-engine.exe"
    if ($LASTEXITCODE) { throw 'Bridge ABI check failed' }
    & $tool --test-output "$PWD/engine/target/release/bt-haptics-engine.exe"
    if ($LASTEXITCODE) { throw 'Bridge output dry run failed' }
    Build-Desktop $player $bridge $LocalArtDir
    $exe = Join-Path $player 'BT-Haptics.exe'
    $hash = (Get-FileHash -LiteralPath $exe).Hash
    & $Python -B tools/acceptance_contract.py player $exe
    if ($LASTEXITCODE) { throw 'Launcher size / OEM byte policy failed.' }
    & $Python -B tools/public_release.py audit $exe (Join-Path $output 'audit') "$ProjectRoot/engine/target/release/bt-haptics-engine.exe" $tool $dll
    if ($LASTEXITCODE) { throw 'Native x64 payload and source-asset audit failed.' }

    # A candidate with the right hash can still be denied ordinary data access.
    # Never roam parent folders in search of a different zone; never edit a label,
    # ADS, ACL, directory, driver or OS policy to make a build pass.
    function Assert-Launchable([string]$file) {
        & $Python -B tools/verify_local_launcher.py $file --same-as $exe
        if ($LASTEXITCODE) { throw "Actual file label/hash rejected: $file." }
        if ((Get-LauncherZone $file) -ne 0) { throw "Not a trusted local launcher path: $file. Nothing was unblocked." }
        & $Python -B tools/verify_local_launcher.py $file --same-as $exe --startup
        if ($LASTEXITCODE) { throw "Actual launcher verification failed: $file. No permissions were changed." }
    }
    Assert-Launchable $exe
    if ($InstallRoot) {
        $rootExe = Join-Path $ProjectRoot 'BT-Haptics.exe'
        if (!(Test-Path -LiteralPath $rootExe) -or (Get-FileHash -LiteralPath $rootExe).Hash -ne $hash) {
            # Stage only in the explicitly selected final directory. Verify its
            # inherited label before replacing anything, then re-check the installed file.
            $stage = Join-Path $ProjectRoot ("BT-Haptics-" + [guid]::NewGuid().ToString('N') + ".exe")
            try {
                [IO.File]::Copy($exe,$stage,$false)
                if ((Get-LauncherZone $stage) -ne 0) { throw 'Root staging path is not local; old root file retained.' }
                & $Python -B tools/verify_local_launcher.py $stage --same-as $exe
                if ($LASTEXITCODE) { throw 'Root staging label/hash rejected; old root file retained.' }
                [IO.File]::Move($stage,$rootExe,$true)
            } finally {
                if ([IO.File]::Exists($stage)) { [IO.File]::Delete($stage) }
            }
        }
        Assert-Launchable $rootExe
    }
    $commit = $null; $dirty = $null
    if (Test-Path .git) {
        $commit = git rev-parse --verify HEAD
        if ($LASTEXITCODE) { throw 'Cannot determine build commit.' }
        $dirty = [bool](git status --porcelain)
        if ($LASTEXITCODE) { throw 'Cannot determine worktree status.' }
    }
    [ordered]@{version=$Version; variant='full-local'; executable='player/BT-Haptics.exe'; commit=$commit
        dirty=$dirty; sha256=$hash; bytes=(Get-Item -LiteralPath $exe).Length
        inventory='audit/bundle-inventory.json'; manualHardware='not verified by software gates'
    } | ConvertTo-Json | Set-Content (Join-Path $output 'BUILD-INFO.json') -Encoding utf8
    Get-FileHash -LiteralPath $exe
} finally { Pop-Location }
