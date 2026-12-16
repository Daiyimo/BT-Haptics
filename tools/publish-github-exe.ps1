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
if ((Get-FileHash -LiteralPath $viiper).Hash -ne '4456B6A5154CD237E1D82868D1EBA947147C2076F1479FFDDAEB5788CB40932F') {
    throw 'Expected the Go 1.26.12 rebuilt libVIIPER ASB14 DLL. See third_party/libviiper/README.md.'
}
$version=([xml](Get-Content -LiteralPath "$root/Directory.Build.props" -Raw)).Project.PropertyGroup.Version
if ($version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.-]+)?$') {throw 'Invalid release version'}
if (!$OutputRoot) {$OutputRoot=Join-Path (Split-Path -Parent $root) 'BT-Haptics-release'}
$full=[IO.Path]::GetFullPath($OutputRoot)
if ($full.TrimEnd('\') -eq $root -or $full.StartsWith($root.TrimEnd('\')+'\',[StringComparison]::OrdinalIgnoreCase)) {
    throw 'Choose an output folder outside the source checkout.'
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
    # The ordinary build supplies the locked Rust tree and runtime notices.
    & ./tools/publish.ps1 -AudioOnly -Python $Python -Version $version -OutputRoot $work
    $audio=Join-Path $work "public-$version"
    Run 'dotnet' @('publish','src/KunpengBridge.Preview','-c','Release','-r','win-x64','--self-contained','true',
        '-p:PublishSingleFile=true','-p:IncludeNativeLibrariesForSelfExtract=true','-p:EnableCompressionInSingleFile=true',
        '-p:RuntimeFrameworkVersion=10.0.16','-o',$bridge)
    $preview=Join-Path $bridge 'KunpengBridge.Preview.exe'
    $library=Join-Path $bridge 'libVIIPER.dll'
    Copy-Item -LiteralPath $viiper -Destination $library
    # Validate the bridge binaries before the Web publish embeds them into the final EXE.
    $engine=Join-Path $root 'engine/target/release/bt-haptics-engine.exe'
    if (!(Test-Path -LiteralPath $engine)) { throw "Missing engine executable: $engine" }
    Run $preview @('--self-test')
    Run $preview @('--probe-library',$library)
    Run $preview @('--test-output',$engine)
    Run 'dotnet' @('publish','src/BT-Haptics.Web','-c','Release','-p:EnableBridgeLab=true',
        "-p:LocalBridgeDir=$bridge",'-p:LocalArtDir=','-p:RuntimeFrameworkVersion=10.0.16','-o',$player)
    $exe=Join-Path $player 'BT-Haptics.exe'
    Run $Python @('tools/public_release.py','audit',$exe,$audit)
    Run 'dotnet' @('run','--project','tools/PublicBundleAudit','-c','Release','--',$audit,
        'engine/target/release/bt-haptics-engine.exe',$preview,$library)
    $ship=Join-Path $work 'attachments'
    $null=New-Item -ItemType Directory -Path $ship
    $name="BT-Haptics-$version-win-x64.exe"
    Copy-Item -LiteralPath $exe -Destination (Join-Path $ship $name)
    Run $Python @('tools/bridge_source.py',"$ship/BT-Haptics-$version-source.zip",'--vendor',"$audio/verification/rust-vendor")
    # The license archive covers the exact EXE; it is not needed to launch the app.
    Run $Python @('-c','import sys,shutil; shutil.make_archive(sys.argv[1], "zip", sys.argv[2])',
        "$ship/BT-Haptics-$version-runtime-licenses","$audio/player/licenses")
    Copy-Item -LiteralPath "$audio/player/BUILD-INFO.json" -Destination "$ship/BUILD-INFO.json"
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
