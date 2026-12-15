# SPDX-License-Identifier: GPL-3.0-only
# Personal desktop build. Does not replace the separate public release workflow.
param(
    [Parameter(Mandatory)][string]$ViiperDll,
    [string]$Version,
    [string]$LocalArtDir
)
$ErrorActionPreference = 'Stop'
if (!$Version) {
    $productVersion = ([xml](Get-Content -LiteralPath "$PSScriptRoot/../Directory.Build.props" -Raw)).Project.PropertyGroup.Version.Trim()
    if ($productVersion -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.-]+)?$') { throw 'Invalid product version' }
    $Version = "$productVersion.local.1"
}
if ($Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+-[a-zA-Z0-9.-]+$') { throw 'Invalid local version' }
$source = (Resolve-Path -LiteralPath $ViiperDll).ProviderPath
$allowed = @(
    '4456B6A5154CD237E1D82868D1EBA947147C2076F1479FFDDAEB5788CB40932F'
)
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..')
try {
    $output = Join-Path $PWD "artifacts/local-$Version"
    $bridge = Join-Path $output 'bridge'
    $player = Join-Path $output 'player'
    & ./tools/build-engine.ps1
    dotnet publish src/KunpengBridge.Preview -c Release -r win-x64 --self-contained true -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true -p:EnableCompressionInSingleFile=true -p:RuntimeFrameworkVersion=10.0.16 -o $bridge
    if ($LASTEXITCODE) { throw 'Preview build failed' }
    $dll = Join-Path $bridge 'libVIIPER.dll'
    Copy-Item -LiteralPath $source -Destination $dll
    if ((Get-FileHash -LiteralPath $dll).Hash -notin $allowed) { throw 'Expected the Go 1.26.12 rebuilt libVIIPER.dll. See third_party/libviiper/README.md.' }
    $tool = Join-Path $bridge 'KunpengBridge.Preview.exe'
    & $tool --self-test
    if ($LASTEXITCODE) { throw 'Bridge self-test failed' }
    & $tool --probe-library $dll
    if ($LASTEXITCODE) { throw 'Bridge ABI check failed' }
    & $tool --test-output "$PWD/engine/target/release/bt-haptics-engine.exe"
    if ($LASTEXITCODE) { throw 'Bridge output dry run failed' }
    $argsList = @('publish','src/BT-Haptics.Web','-c','Release','-p:EnableBridgeLab=true',"-p:LocalBridgeDir=$bridge","-p:Version=$Version",'-p:RuntimeFrameworkVersion=10.0.16','-o',$player)
    if ($LocalArtDir) { $argsList += "-p:LocalArtDir=$((Resolve-Path -LiteralPath $LocalArtDir).ProviderPath)" }
    dotnet @argsList
    if ($LASTEXITCODE) { throw 'Desktop build failed' }
    Get-FileHash -LiteralPath (Join-Path $player 'BT-Haptics.exe')
} finally { Pop-Location }
