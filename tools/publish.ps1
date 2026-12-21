# SPDX-License-Identifier: GPL-3.0-only
[CmdletBinding()]
param(
    [string]$DotNet = 'dotnet',
    [string]$Python = 'python',
    [ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.-]+)?$')]
    [string]$Version,
    [ValidatePattern('^10\.0\.[0-9]+$')]
    [string]$RuntimeVersion = '10.0.16',
    [string]$OutputRoot,
    [switch]$AudioOnly,
    [string]$ViiperDll,
    [switch]$DesktopCandidate,
    [switch]$InstallRoot
)
$ErrorActionPreference='Stop'
function Run-Checked([string]$cmd, [string[]]$argsList) {
    & $cmd @argsList
    if ($LASTEXITCODE -ne 0) { throw "$cmd failed with code $LASTEXITCODE." }
}
$root = Split-Path -Parent $PSScriptRoot
if (!$AudioOnly) {
    if (!(Test-Path -LiteralPath "$PSScriptRoot/publish-local.ps1")) {
        throw 'This source archive contains audio only. Use -AudioOnly or download the full source archive.'
    }
    if (!$ViiperDll) { $ViiperDll = Join-Path $root '.tools/libviiper-out/libVIIPER.dll' }
    if (!(Test-Path -LiteralPath $ViiperDll -PathType Leaf)) {
        throw 'DualSense requires libVIIPER.dll. See third_party/libviiper/README.md and pass -ViiperDll. For the audio-only archive use -AudioOnly.'
    }
    & "$PSScriptRoot/publish-local.ps1" -ViiperDll $ViiperDll -Version $Version -OutputRoot $OutputRoot -DotNet $DotNet -RuntimeVersion $RuntimeVersion -DesktopCandidate:$DesktopCandidate -InstallRoot:$InstallRoot
    return
}
if ($DesktopCandidate -or $InstallRoot -or $ViiperDll) { throw 'The audio-only package cannot replace the desktop launcher or embed a bridge.' }
if (!$Version) {
    $Version = ([xml](Get-Content -LiteralPath "$root/Directory.Build.props" -Raw)).Project.PropertyGroup.Version
    if ($Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.-]+)?$') { throw 'Invalid product version' }
}
if (!$OutputRoot) { $OutputRoot = Join-Path $root 'artifacts' }
$dest = Join-Path ([IO.Path]::GetFullPath($OutputRoot)) "public-$Version"
if (Test-Path -LiteralPath $dest) { throw "Release output already exists. Use a new version or move the prior artifact: $dest" }
$player = Join-Path $dest 'player'
$audit = Join-Path $dest 'verification'
$vendor = Join-Path $audit 'rust-vendor'
New-Item -ItemType Directory -Path $player,$audit | Out-Null
Push-Location -LiteralPath $root
try {
    & ./tools/build-engine.ps1
    Run-Checked $DotNet @('publish','src/BT-Haptics.Web','-c','Release','-p:UsePrebuiltRust=true','-o',$player,
        '-p:EnableBridgeLab=false',"-p:Version=$Version","-p:RuntimeFrameworkVersion=$RuntimeVersion")
    # Verify the shipped single file, not the intermediate bin/obj DLLs.
    Run-Checked $Python @('tools/public_release.py','audit',"$player/BT-Haptics.exe",$audit)
    Run-Checked $DotNet @('run','--project','tools/PublicBundleAudit','-c','Release','--',$audit,'engine/target/release/bt-haptics-engine.exe')
    Copy-Item -LiteralPath 'LICENSE','THIRD_PARTY_NOTICES.md','CHANGELOG.md' -Destination $player
    Copy-Item -LiteralPath 'docs/public-release.md' -Destination "$player/README.md"
    $legal = Join-Path $player 'licenses'
    & ./tools/collect-licenses.ps1 $vendor $legal $RuntimeVersion
    Run-Checked $Python @('tools/public_release.py','pack',$root,$player,$vendor,$dest,$Version)
    Get-Content -LiteralPath "$dest/SHA256SUMS.txt"
} finally { Pop-Location }
