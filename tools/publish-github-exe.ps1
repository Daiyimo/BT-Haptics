# SPDX-License-Identifier: GPL-3.0-only
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ViiperDll,
    [string]$Python = 'python',
    [string]$OutputRoot
)
$ErrorActionPreference='Stop'
function Run([string]$program,[string[]]$arguments) {
    & $program @arguments
    if ($LASTEXITCODE -ne 0) { throw "$program returned $LASTEXITCODE" }
}
$root=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).ProviderPath
$viiper=(Resolve-Path -LiteralPath $ViiperDll).ProviderPath
if ((Get-FileHash -LiteralPath $viiper).Hash -ne '6BBB42AD59D633EC48744DBF373DCBFAB323C9A338921BC0CA3D6C92332FB8B3') {
    throw 'Expected the Go 1.26.12 rebuilt libVIIPER ASB14 DLL with bth-sized-log.patch. See third_party/libviiper/README.md.'
}
$version=([xml](Get-Content -LiteralPath "$root/Directory.Build.props" -Raw)).Project.PropertyGroup.Version
if ($version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.-]+)?$') {throw 'Invalid release version'}
if (!$OutputRoot) {$OutputRoot=Join-Path (Split-Path -Parent $root) 'BT-Haptics-release'}
$full=[IO.Path]::GetFullPath($OutputRoot)
if ($full.TrimEnd('\') -eq $root -or ($full.StartsWith($root.TrimEnd('\')+'\',[StringComparison]::OrdinalIgnoreCase) -and
    !$full.StartsWith((Join-Path $root 'artifacts')+'\',[StringComparison]::OrdinalIgnoreCase))) {
    throw 'Choose an output folder outside the source checkout or under artifacts/.'
}
$destination=Join-Path $full $version
if (Test-Path -LiteralPath $destination) {throw "Release output already exists: $destination"}
$work=Join-Path $full ('build-'+$version+'-'+[guid]::NewGuid().ToString('N').Substring(0,8))
$bridge=Join-Path $work 'bridge'
$player=Join-Path $work 'player'
$audit=Join-Path $work 'verification'
$null=New-Item -ItemType Directory -Path $work
Push-Location -LiteralPath $root
try {
    $vendor = Join-Path $audit 'rust-vendor'
    $legal = Join-Path $work 'licenses'
    $runtime = '10.0.16'
    & ./tools/build-engine.ps1
    # MSBuild's ordinary Cargo target uses different flags. Keep the exact
    # remapped /Brepro outputs from build-engine.ps1 through both publishes.
    $engine=Join-Path $root 'engine/target/release/bt-haptics-engine.exe'
    $core=Join-Path $root 'engine/target/release/bt_haptics_bridge.dll'
    $before = @{}
    foreach ($bin in $engine,$core) { $before[$bin] = (Get-FileHash -LiteralPath $bin).Hash }
    $rustVersion = (Get-Content engine/Cargo.toml | Select-String '^version = "([^"]+)"$').Matches.Groups[1].Value
    if ($rustVersion -ne $version) { throw 'Cargo and product versions must match.' }
    Run 'dotnet' @('publish','src/KunpengBridge.Preview','-c','Release','-p:UsePrebuiltRust=true','-r','win-x64','--self-contained','true',
        '-p:PublishSingleFile=true','-p:IncludeNativeLibrariesForSelfExtract=true','-p:EnableCompressionInSingleFile=true',
        "-p:RuntimeFrameworkVersion=$runtime",'-o',$bridge)
    $preview=Join-Path $bridge 'KunpengBridge.Preview.exe'
    $library=Join-Path $bridge 'libVIIPER.dll'
    Copy-Item -LiteralPath $viiper -Destination $library
    # Validate the bridge binaries before the Web publish embeds them into the final EXE.
    Run $preview @('--self-test')
    Run $preview @('--probe-library',$library,'--engine',$engine)
    Run $preview @('--loopback-test',$library,'--engine',$engine)
    Run $Python @('tests/usbip_loopback.py',$engine,$library)
    Run $preview @('--test-output',$engine)
    Run 'dotnet' @('publish','src/BT-Haptics.Web','-c','Release','-p:UsePrebuiltRust=true','-p:EnableBridgeLab=true',
        "-p:LocalBridgeDir=$bridge",'-p:LocalArtDir=',"-p:RuntimeFrameworkVersion=$runtime",'-o',$player)
    $exe=Join-Path $player 'BT-Haptics.exe'
    Run $Python @('tools/public_release.py','audit',$exe,$audit)
    foreach ($bin in $engine,$core) {
        if ((Get-FileHash -LiteralPath $bin).Hash -ne $before[$bin]) { throw "Rust binary changed during publish: $bin" }
    }
    Run 'dotnet' @('run','--project','tools/PublicBundleAudit','-c','Release','--',$audit,
        $engine,$preview,$library,$core)
    $ship=Join-Path $work 'attachments'
    $null=New-Item -ItemType Directory -Path $ship
    $name="BT-Haptics-$version-win-x64.exe"
    Copy-Item -LiteralPath $exe -Destination (Join-Path $ship $name)
    & ./tools/collect-licenses.ps1 $vendor $legal $runtime
    Copy-Item -LiteralPath 'third_party/libviiper/licenses' -Destination "$legal/libviiper" -Recurse
    Copy-Item -LiteralPath 'third_party/libviiper/LICENSE.txt','third_party/libviiper/README.md' -Destination "$legal/libviiper"
    # Record the four exact resources compared against the final bundle above.
    $hashes = [ordered]@{}
    foreach ($component in $engine,$core,$preview,$library) {
        $hashes[[IO.Path]::GetFileName($component)] = (Get-FileHash -LiteralPath $component).Hash.ToLowerInvariant()
    }
    $commit = $null
    $dirty = $null
    if (Test-Path -LiteralPath .git) {
        $commit = git rev-parse --verify HEAD
        if ($LASTEXITCODE) { throw 'Cannot identify HEAD' }
        $dirty = [bool](git status --porcelain)
        if ($LASTEXITCODE) { throw 'Cannot verify source state' }
    }
    $info = Join-Path $ship 'BUILD-INFO.json'
    [ordered]@{
        variant='full'; version=$version; commit=$commit; dirty=$dirty
        executable=$name; sha256=(Get-FileHash -LiteralPath "$ship/$name").Hash.ToLowerInvariant()
        embeddedSha256=$hashes; dotnetRuntime=$runtime; rustPackage=$rustVersion; rustToolchain=(Get-Content engine/rust-toolchain.toml | Select-String '^channel = "([^"]+)"$').Matches.Groups[1].Value
        viiper='v0.7.0-asb14'; viiperLogPatchSha256=(Get-FileHash -LiteralPath 'third_party/libviiper/bth-sized-log.patch').Hash.ToLowerInvariant(); go='1.26.12'; llvmMingw='20260826-ucrt-x86_64'
    } | ConvertTo-Json | Set-Content -LiteralPath $info -Encoding utf8NoBOM
    Copy-Item -LiteralPath $info -Destination $legal
    Run $Python @('tools/bridge_source.py',"$ship/BT-Haptics-$version-source.zip",'--vendor',$vendor,'--info',$info)
    Run $Python @('tools/public_release.py','licenses',$legal,"$ship/BT-Haptics-$version-runtime-licenses.zip")
    Get-ChildItem -LiteralPath $ship -File | Sort-Object Name | ForEach-Object {
        '{0}  {1}' -f (Get-FileHash -LiteralPath $_.FullName).Hash.ToLowerInvariant(), $_.Name
    } | Set-Content -LiteralPath "$ship/SHA256SUMS.txt" -Encoding ascii
    if (Test-Path -LiteralPath $destination) {throw "Release output already exists: $destination"}
    $resolvedShip=(Resolve-Path -LiteralPath $ship).ProviderPath
    if ($resolvedShip -ne (Join-Path $work 'attachments')) {throw 'Unexpected staging directory'}
    Move-Item -LiteralPath $resolvedShip -Destination $destination
    Write-Host "Release attachments: $destination"
} finally {
    Pop-Location
}
