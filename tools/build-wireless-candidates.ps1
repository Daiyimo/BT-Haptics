# SPDX-License-Identifier: GPL-3.0-only
# Builds separately labelled local validation artifacts; never a GitHub Release attachment.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$RuntimeEngine,
    [Parameter(Mandatory)][string]$LabEngine,
    [Parameter(Mandatory)][string]$BridgeDir,
    [Parameter(Mandatory)][string]$OutputRoot,
    [string]$Python='python',
    [string]$DailyDesktopTarget,
    [string]$LabDesktopTarget
)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/cargo.ps1"
Push-Location -LiteralPath $ProjectRoot
try {
    $head=git rev-parse --verify HEAD
    if ($LASTEXITCODE -or (git status --porcelain)) { throw 'Candidate needs a clean committed tree.' }
    if (!$DailyDesktopTarget) { $DailyDesktopTarget=Join-Path $ProjectRoot 'desktop/target/receiver-runtime' }
    if (!$LabDesktopTarget) { $LabDesktopTarget=Join-Path $ProjectRoot 'desktop/target/receiver-lab' }
    $DailyDesktopTarget=[IO.Path]::GetFullPath($DailyDesktopTarget).TrimEnd('\','/')
    $LabDesktopTarget=[IO.Path]::GetFullPath($LabDesktopTarget).TrimEnd('\','/')
    if ($DailyDesktopTarget -ieq $LabDesktopTarget) { throw 'Wireless desktop variants require separate targets.' }
    $RuntimeEngine=(Resolve-Path -LiteralPath $RuntimeEngine).ProviderPath
    $LabEngine=(Resolve-Path -LiteralPath $LabEngine).ProviderPath
    $BridgeDir=(Resolve-Path -LiteralPath $BridgeDir).ProviderPath
    # Compatibility: BridgeDir is only a source for the pinned VIIPER DLL.
    # A neighbouring, externally supplied PadLink EXE/manifest is never used,
    # even if its version, hash or claimed commit looks compatible.
    $dllSource=Join-Path $BridgeDir 'libVIIPER.dll'
    $knownDll='6BBB42AD59D633EC48744DBF373DCBFAB323C9A338921BC0CA3D6C92332FB8B3'
    if ((Get-FileHash -LiteralPath $dllSource).Hash -ne $knownDll) { throw 'Expected audited source-built VIIPER ASB14.' }
    if ((Get-FileHash -LiteralPath $RuntimeEngine).Hash -eq (Get-FileHash -LiteralPath $LabEngine).Hash) { throw 'Wireless engine variants unexpectedly identical.' }
    function Confirm-EngineBuild([string]$file,[string]$feature) {
        $target=Split-Path -Parent (Split-Path -Parent $file)
        $manifest=Join-Path $target 'receiver-engine-build-info.json'
        if (!(Test-Path -LiteralPath $manifest -PathType Leaf)) { throw "Missing actual source-build manifest: $manifest" }
        $info=Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json
        if ($info.schema -ne 1 -or $info.commit -cne $head -or $info.dirty -ne $false -or
            $info.version -cne $ProductVersion -or $info.feature -cne $feature -or
            $info.executable -cne 'release/bt-haptics-engine.exe' -or
            (Join-Path $target 'release/bt-haptics-engine.exe') -ine $file -or
            $info.sha256 -ne (Get-FileHash -LiteralPath $file).Hash -or
            $info.bytes -ne (Get-Item -LiteralPath $file).Length) {
            throw 'Wireless engine actual source/feature/version/path/hash manifest does not match this checkout.'
        }
        return $manifest
    }
    $dailyManifest=Confirm-EngineBuild $RuntimeEngine 'receiver-runtime'
    $labManifest=Confirm-EngineBuild $LabEngine 'lab-receiver-grip'
    # These two flags are strictly software-only or malformed/no-consent.
    & $Python -X utf8 -B tools/acceptance_contract.py daily-engine $RuntimeEngine
    if ($LASTEXITCODE) { throw 'Daily engine boundary failed.' }
    & $Python -X utf8 -B tools/acceptance_contract.py lab-engine $LabEngine
    if ($LASTEXITCODE) { throw 'Lab engine software/real-host contract failed.' }
    $output=[IO.Path]::GetFullPath($OutputRoot)
    $candidateBridge=Join-Path $output "bridge-$ProductVersion"
    foreach ($folder in $candidateBridge,(Join-Path $output "daily-$ProductVersion"),(Join-Path $output "lab-$ProductVersion")) {
        if (Test-Path -LiteralPath $folder) { throw "Existing candidate untouched: $folder" }
    }
    $sourceState=@{Commit=$head;Dirty=$false}
    Build-PadLink $candidateBridge
    $padInfo=Confirm-PadLinkBuild $candidateBridge $sourceState
    $pad=Join-Path $candidateBridge 'KunpengBridge.Preview.exe'
    $dll=Join-Path $candidateBridge 'libVIIPER.dll'
    Copy-Item -LiteralPath $dllSource -Destination $dll
    if ((Get-FileHash -LiteralPath $dll).Hash -ne $knownDll) { throw 'Copied VIIPER bytes changed.' }
    foreach ($variant in 'daily','lab') {
        $engine = if ($variant -eq 'daily') { $RuntimeEngine } else { $LabEngine }
        $target = if ($variant -eq 'daily') { $DailyDesktopTarget } else { $LabDesktopTarget }
        $hash=(Get-FileHash -LiteralPath $engine).Hash
        $dest=Join-Path ([IO.Path]::GetFullPath($OutputRoot)) "$variant-$ProductVersion"
        if (Test-Path -LiteralPath $dest) { throw "Existing candidate untouched: $dest" }
        $player=Join-Path $dest 'player'
        if ((Confirm-PadLinkBuild $candidateBridge $sourceState).sha256 -ne $padInfo.sha256) { throw 'Source-built PadLink changed.' }
        & $Python -B tools/acceptance_contract.py ds-driverless $pad $engine $dll --variant $variant --report (Join-Path $dest 'audit/flydigi-ds-driverless.json')
        if ($LASTEXITCODE) { throw "Actual linked $variant Flydigi driverless DS contract failed." }
        Build-WirelessDesktop $player $candidateBridge $engine $variant $target
        $exe=Join-Path $player 'BT-Haptics.exe'
        & $Python -X utf8 -B tools/acceptance_contract.py candidate-player $exe $engine --variant $variant
        if ($LASTEXITCODE) { throw 'Nonrelease candidate OEM/variant policy failed.' }
        & $Python -X utf8 -B tools/public_release.py audit $exe (Join-Path $dest 'audit') $engine $pad $dll
        if ($LASTEXITCODE -or (Get-FileHash -LiteralPath $engine).Hash -ne $hash) { throw 'Candidate PE, unique component or source identity audit failed.' }
        & $Python -X utf8 -B tests/e2e/bundled_contract_isolated.py --player $exe --variant $variant --out (Join-Path $dest 'browser-contract')
        if ($LASTEXITCODE) { throw "Actual isolated $variant browser/unauthorized route test failed." }
        & $Python -X utf8 -B tools/acceptance_contract.py browser (Join-Path $dest 'browser-contract/report.json') $exe --variant $variant
        if ($LASTEXITCODE) { throw "Missing $variant packaged browser anchors." }
        if ((git rev-parse HEAD) -ne $head -or (git status --porcelain)) { throw 'Candidate source changed during build.' }
        $engineFeatures=if ($variant -eq 'daily') {'receiver-runtime'} else {'lab-receiver-grip'}
        $desktopFeatures=if ($variant -eq 'daily') {'full,wireless-receiver-process'} else {'full,wireless-receiver-lab'}
        $inventory=Get-Content -LiteralPath (Join-Path $dest 'audit/bundle-inventory.json') -Raw|ConvertFrom-Json
        $manifest=if ($variant -eq 'daily') {$dailyManifest} else {$labManifest}
        if ((Confirm-EngineBuild $engine $engineFeatures) -cne $manifest) { throw 'Engine source manifest changed.' }
        Copy-Item -LiteralPath $manifest -Destination (Join-Path $dest 'audit/engine-build-info.json')
        if ((Confirm-PadLinkBuild $candidateBridge $sourceState).sha256 -ne $padInfo.sha256 -or
            (Get-FileHash -LiteralPath $dll).Hash -ne $knownDll) { throw 'Bridge source manifest or bytes changed.' }
        Copy-Item -LiteralPath (Join-Path $candidateBridge 'padlink-build-info.json') -Destination (Join-Path $dest 'audit/padlink-build-info.json')
        [ordered]@{version=$ProductVersion;variant=$variant;scope='local candidate, not ordinary release';
            executable='player/BT-Haptics.exe';commit=$head;dirty=$false;engineSha256=$hash;
            sha256=(Get-FileHash -LiteralPath $exe).Hash;bytes=(Get-Item -LiteralPath $exe).Length;
            engineFeatures=@($engineFeatures);desktopFeatures=$desktopFeatures.Split(',');embedded=$inventory;
            inventory='audit/bundle-inventory.json';engineBuildInfo='audit/engine-build-info.json';browserContract='browser-contract/report.json';
            padlinkBuildInfo='audit/padlink-build-info.json';padlinkSha256=$padInfo.sha256;
            flydigiDsSoftware='audit/flydigi-ds-driverless.json';
            physicalAcceptance='not performed for this candidate; requires fresh user authorization'
        } | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $dest 'BUILD-INFO.json') -Encoding utf8
        Get-Content -LiteralPath (Join-Path $dest 'BUILD-INFO.json')
    }
} finally { Pop-Location }
