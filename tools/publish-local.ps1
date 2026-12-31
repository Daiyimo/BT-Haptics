# SPDX-License-Identifier: GPL-3.0-only
# Personal desktop build. Does not replace the separate public release workflow.
param(
    [Parameter(Mandatory)][string]$ViiperDll,
    [string]$Version,
    [string]$LocalArtDir,
    [string]$Python = 'python',
    [string]$OutputRoot,
    [string]$ReceiverLabTarget,
    [string]$ReceiverRuntimeTarget,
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
    if (!$OutputRoot) { $OutputRoot = Join-Path $PWD 'artifacts' }
    $output = Join-Path ([IO.Path]::GetFullPath($OutputRoot)) "local-$Version"
    if (Test-Path -LiteralPath $output) { throw "Choose a fresh -OutputRoot. Existing candidate untouched: $output" }
    $initial = Get-BuildSourceState
    if ($initial.Dirty) { throw 'Source worktree is dirty. Commit or create an isolated clean candidate before packaging.' }
    & ./tools/build-engine.ps1
    & $Python -X utf8 -B tools/acceptance_contract.py nonraw-engine "$ProjectRoot/engine/target/release/bt-haptics-engine.exe" --variant ordinary
    if ($LASTEXITCODE) { throw 'Ordinary raw feature isolation failed before any engine execution.' }
    # A failed contract must stop publication before any existing root launcher is touched.
    & $Python -X utf8 -B tools/acceptance_contract.py source
    if ($LASTEXITCODE) { throw 'Source contracts failed.' }
    # A separate, freshly linked lab engine must pass the actual Desktop
    # subprocess/lease test before packaging the ordinary release. Nothing
    # from this target is embedded in the normal player.
    if (!$ReceiverLabTarget) { $ReceiverLabTarget=Join-Path $ProjectRoot 'engine/target/receiver-lab' }
    $ReceiverLabTarget=[IO.Path]::GetFullPath($ReceiverLabTarget)
    & ./tools/build-engine.ps1 -ReceiverLab -TargetDir $ReceiverLabTarget
    $labEngine=Join-Path $ReceiverLabTarget 'release/bt-haptics-engine.exe'
    $labHash=(Get-FileHash -LiteralPath $labEngine).Hash
    & $Python -X utf8 -B tools/acceptance_contract.py lab-engine $labEngine
    if ($LASTEXITCODE -or (Get-FileHash -LiteralPath $labEngine).Hash -ne $labHash) { throw 'Independent lab engine/host IPC software contract failed.' }
    if (!$ReceiverRuntimeTarget) { $ReceiverRuntimeTarget=Join-Path $ProjectRoot 'engine/target/receiver-runtime' }
    $ReceiverRuntimeTarget=[IO.Path]::GetFullPath($ReceiverRuntimeTarget)
    if ($ReceiverRuntimeTarget.TrimEnd('\','/') -ieq $ReceiverLabTarget.TrimEnd('\','/')) { throw 'Daily and lab engine targets must be separate.' }
    & ./tools/build-engine.ps1 -ReceiverRuntime -TargetDir $ReceiverRuntimeTarget
    $runtimeEngine=Join-Path $ReceiverRuntimeTarget 'release/bt-haptics-engine.exe'
    $runtimeHash=(Get-FileHash -LiteralPath $runtimeEngine).Hash
    & $Python -X utf8 -B tools/acceptance_contract.py daily-engine $runtimeEngine
    if ($LASTEXITCODE -or (Get-FileHash -LiteralPath $runtimeEngine).Hash -ne $runtimeHash) { throw 'Independent daily candidate engine contract failed.' }
    & $Python -X utf8 -B tests/e2e/game_detection_static.py
    if ($LASTEXITCODE) { throw 'Offline game-page regression failed; install the documented Playwright runtime.' }
    $photo = Join-Path $ProjectRoot 'local-art/apex5.png'
    $photoArgs = @()
    if (Test-Path -LiteralPath $photo -PathType Leaf) { $photoArgs = @('--local-photo', $photo) }
    & $Python -X utf8 -B tests/e2e/device_contract_static.py @photoArgs
    if ($LASTEXITCODE) { throw 'Three-view input/device contract failed.' }
    $bridge = Join-Path $output 'bridge'
    $player = Join-Path $output 'player'
    Build-PadLink $bridge
    $padInfo=Confirm-PadLinkBuild $bridge $initial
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
    & $Python -B tools/acceptance_contract.py ds-driverless $tool "$ProjectRoot/engine/target/release/bt-haptics-engine.exe" $dll --variant ordinary --report (Join-Path $output 'audit/flydigi-ds-driverless.json')
    if ($LASTEXITCODE) { throw 'Actual linked Flydigi driverless DS contract failed.' }
    Build-Desktop $player $bridge $LocalArtDir
    $exe = Join-Path $player 'BT-Haptics.exe'
    $hash = (Get-FileHash -LiteralPath $exe).Hash
    & $Python -B tools/acceptance_contract.py player $exe "$ProjectRoot/engine/target/release/bt-haptics-engine.exe"
    if ($LASTEXITCODE) { throw 'Launcher size / OEM byte policy failed.' }
    & $Python -B tools/public_release.py audit $exe (Join-Path $output 'audit') "$ProjectRoot/engine/target/release/bt-haptics-engine.exe" $tool $dll
    if ($LASTEXITCODE) { throw 'Native x64 payload and source-asset audit failed.' }
    foreach ($candidate in @(
        @{target=$ReceiverLabTarget;feature='lab-receiver-grip';hash=$labHash;name='receiver-lab-engine-build-info.json'},
        @{target=$ReceiverRuntimeTarget;feature='receiver-runtime';hash=$runtimeHash;name='receiver-runtime-engine-build-info.json'})) {
        $manifest=Join-Path $candidate.target 'receiver-engine-build-info.json'
        $built=Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json
        if ($built.schema -ne 1 -or $built.commit -cne $initial.Commit -or $built.dirty -ne $false -or
            $built.version -cne $Version -or $built.feature -cne $candidate.feature -or $built.sha256 -ne $candidate.hash -or
            $built.executable -cne 'release/bt-haptics-engine.exe' -or
            (Get-FileHash -LiteralPath (Join-Path $candidate.target $built.executable)).Hash -ne $built.sha256) {
            throw 'Separate engine source/version/feature/byte provenance no longer matches.'
        }
        Copy-Item -LiteralPath $manifest -Destination (Join-Path $output ('audit/'+$candidate.name))
    }

    function Confirm-LocalOrigin([string]$file) {
        if (Get-Item -LiteralPath $file -Stream Zone.Identifier -ErrorAction SilentlyContinue) {
            throw "Launcher has an explicit Zone.Identifier: $file. Not starting or unblocking it."
        }
        $zone = Get-LauncherZone $file
        if ($zone -ne 0) { Write-Warning "URLMON maps this path to Zone $zone; not proof of failure. Final hash, mandatory integrity and ordinary startup determine local acceptance." }
    }

    # A candidate with the right hash can still be denied ordinary data access.
    # Never roam parent folders in search of a different zone; never edit a label,
    # ADS, ACL, directory, driver or OS policy to make a build pass.
    function Assert-Launchable([string]$file) {
        & $Python -B tools/verify_local_launcher.py $file --same-as $exe
        if ($LASTEXITCODE) { throw "Actual file label/hash rejected: $file." }
        Confirm-LocalOrigin $file
        & $Python -B tools/verify_local_launcher.py $file --same-as $exe --startup --production-routes
        if ($LASTEXITCODE) { throw "Actual launcher verification failed: $file. No permissions were changed." }
    }
    Assert-Launchable $exe
    & $Python -X utf8 -B tests/e2e/bundled_contract_isolated.py --player $exe --variant ordinary --out (Join-Path $output 'browser-contract')
    if ($LASTEXITCODE) { throw 'Isolated actual ordinary EXE browser contract failed.' }
    & $Python -X utf8 -B tools/acceptance_contract.py browser (Join-Path $output 'browser-contract/report.json') $exe
    if ($LASTEXITCODE) { throw 'Missing ordinary packaged browser anchors.' }
    if ((Confirm-PadLinkBuild $bridge $initial).sha256 -ne $padInfo.sha256) { throw 'PadLink provenance changed during build.' }
    Copy-Item -LiteralPath (Join-Path $bridge 'padlink-build-info.json') -Destination (Join-Path $output 'audit/padlink-build-info.json')
    $current = Get-BuildSourceState
    if ($current.Commit -ne $initial.Commit -or $current.Dirty -ne $initial.Dirty) {
        throw 'Source state changed during the build; candidate not accepted.'
    }
    $commit = $initial.Commit; $dirty = $initial.Dirty
    if ($InstallRoot) {
        $rootExe = Join-Path $ProjectRoot 'BT-Haptics.exe'
        if ((Test-Path -LiteralPath $rootExe) -and (Get-FileHash -LiteralPath $rootExe).Hash -eq $hash) {
            Assert-Launchable $rootExe
        } else {
            # Both temporary names are in the selected root. Keep previous bytes
            # recoverable until the installed path (not the stage) actually works.
            $id = [guid]::NewGuid().ToString('N')
            $stage = Join-Path $ProjectRoot ("BT-Haptics-" + $id + ".exe")
            $backup = Join-Path $ProjectRoot ("BT-Haptics-" + $id + ".previous")
            $replaced = $false; $existed = [IO.File]::Exists($rootExe)
            try {
                [IO.File]::Copy($exe,$stage,$false)
                Confirm-LocalOrigin $stage
                & $Python -B tools/verify_local_launcher.py $stage --same-as $exe
                if ($LASTEXITCODE) { throw 'Root staging label/hash rejected; old root file retained.' }
                if ($existed) { [IO.File]::Replace($stage,$rootExe,$backup) }
                else { [IO.File]::Move($stage,$rootExe) }
                $replaced = $true
                Assert-Launchable $rootExe
                if ($existed) { [IO.File]::Delete($backup) }
            } catch {
                if ($replaced -and $existed -and [IO.File]::Exists($backup)) {
                    try { [IO.File]::Replace($backup,$rootExe,$null) }
                    catch { throw "Root check and rollback failed. Original retained at $backup. Do not use the candidate." }
                } elseif ($replaced -and !$existed) {
                    [IO.File]::Delete($rootExe)
                }
                throw
            } finally {
                if ([IO.File]::Exists($stage)) { [IO.File]::Delete($stage) }
            }
        }
    }
    [ordered]@{version=$Version; variant='full-local'; executable='player/BT-Haptics.exe'; commit=$commit
        dirty=$dirty; sha256=$hash; bytes=(Get-Item -LiteralPath $exe).Length
        inventory='audit/bundle-inventory.json'; receiverLabEngineSha256=$labHash; receiverRuntimeEngineSha256=$runtimeHash
        receiverLabEngineBuildInfo='audit/receiver-lab-engine-build-info.json'; receiverRuntimeEngineBuildInfo='audit/receiver-runtime-engine-build-info.json'
        browserContract='browser-contract/report.json'; manualHardware='not verified by software gates'
        padlinkBuildInfo='audit/padlink-build-info.json'; padlinkSha256=$padInfo.sha256
        flydigiDsSoftware='audit/flydigi-ds-driverless.json'
    } | ConvertTo-Json | Set-Content (Join-Path $output 'BUILD-INFO.json') -Encoding utf8
    Get-FileHash -LiteralPath $exe
} finally { Pop-Location }
