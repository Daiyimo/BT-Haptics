# SPDX-License-Identifier: GPL-3.0-only
# Personal desktop build. Does not replace the separate public release workflow.
param(
    [Parameter(Mandatory)][string]$ViiperDll,
    [string]$Version,
    [string]$LocalArtDir,
    [string]$OutputRoot,
    [string]$DotNet = 'dotnet',
    [ValidatePattern('^10\.0\.[0-9]+$')][string]$RuntimeVersion = '10.0.16',
    [switch]$DesktopCandidate,
    [switch]$InstallRoot
)
$ErrorActionPreference = 'Stop'
if ($DesktopCandidate -and $InstallRoot) { throw 'Choose either -DesktopCandidate or -InstallRoot.' }
function Get-LauncherZone([string]$FilePath) {
    # Ask Windows about the installed file. Checking Zone.Identifier alone
    # misses files in directories with an inherited low integrity label.
    if (-not ('BTHaptics.LauncherZone' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace BTHaptics {
    [ComImport, Guid("79EAC9EE-BAF9-11CE-8C82-00AA004BA90B"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    internal interface IInternetSecurityManager {
        void SetSecuritySite(IntPtr site);
        void GetSecuritySite(out IntPtr site);
        [PreserveSig] int MapUrlToZone([MarshalAs(UnmanagedType.LPWStr)] string url, out int zone, int flags);
    }
    public static class LauncherZone {
        [DllImport("urlmon.dll")]
        private static extern int CoInternetCreateSecurityManager(IntPtr services, out IInternetSecurityManager security, int reserved);
        public static int Read(string file) {
            Marshal.ThrowExceptionForHR(CoInternetCreateSecurityManager(IntPtr.Zero, out var manager, 0));
            try {
                Marshal.ThrowExceptionForHR(manager.MapUrlToZone(new Uri(file).AbsoluteUri, out var zone, 0));
                return zone;
            } finally { Marshal.ReleaseComObject(manager); }
        }
    }
}
'@
    }
    [BTHaptics.LauncherZone]::Read($FilePath)
}

if (!$Version) {
    $productVersion = ([xml](Get-Content -LiteralPath "$PSScriptRoot/../Directory.Build.props" -Raw)).Project.PropertyGroup.Version.Trim()
    if ($productVersion -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.-]+)?$') { throw 'Invalid product version' }
    $Version = $productVersion
}
if ($Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[a-zA-Z0-9.-]+)?$') { throw 'Invalid local version' }
$source = (Resolve-Path -LiteralPath $ViiperDll).ProviderPath
$allowed = @(
    '6BBB42AD59D633EC48744DBF373DCBFAB323C9A338921BC0CA3D6C92332FB8B3'
)
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..')
try {
    if (!$OutputRoot) { $OutputRoot = Join-Path $PWD 'artifacts' }
    $output = Join-Path ([IO.Path]::GetFullPath($OutputRoot)) "local-$Version"
    $bridge = Join-Path $output 'bridge'
    $player = Join-Path $output 'player'
    & ./tools/build-engine.ps1
    & $DotNet publish src/KunpengBridge.Preview -c Release -p:UsePrebuiltRust=true -r win-x64 --self-contained true -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true -p:EnableCompressionInSingleFile=true "-p:RuntimeFrameworkVersion=$RuntimeVersion" -o $bridge
    if ($LASTEXITCODE) { throw 'Preview build failed' }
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
    $argsList = @('publish','src/BT-Haptics.Web','-c','Release','-p:UsePrebuiltRust=true','-p:EnableBridgeLab=true',"-p:LocalBridgeDir=$bridge","-p:Version=$Version","-p:RuntimeFrameworkVersion=$RuntimeVersion",'-o',$player)
    if ($LocalArtDir) { $argsList += "-p:LocalArtDir=$((Resolve-Path -LiteralPath $LocalArtDir).ProviderPath)" }
    & $DotNet @argsList
    if ($LASTEXITCODE) { throw 'Desktop build failed' }
    $exe = Join-Path $player 'BT-Haptics.exe'
    $hash = (Get-FileHash -LiteralPath $exe).Hash
    # Check every locally built player, including the one left in artifacts.
    # Re-create bytes in a new file so an old target's ACL/streams are not copied.
    $targets = @($exe)
    if ($InstallRoot) { $targets += Join-Path $PWD 'BT-Haptics.exe' }
    foreach ($target in $targets) {
        if ($target -eq $exe -and (Get-LauncherZone $exe) -eq 0) { continue }
        $directory = Split-Path -Parent $target
        $ready = $false
        while ($directory) {
            $stage = Join-Path $directory ("BT-Haptics-$([guid]::NewGuid().ToString('N')).exe")
            $created = $false
            try {
                $stream = [IO.File]::Open($stage, 'CreateNew', 'Write', 'None')
                $created = $true
                try {
                    $inputFile = [IO.File]::OpenRead($exe)
                    try { $inputFile.CopyTo($stream) } finally { $inputFile.Dispose() }
                } finally { $stream.Dispose() }
                if ((Get-LauncherZone $stage) -eq 0) {
                    if ((Get-FileHash -LiteralPath $stage).Hash -ne $hash) { throw 'Staged launcher hash mismatch.' }
                    [IO.File]::Move($stage, $target, $true)
                    $ready = $true
                    break
                }
            } finally {
                if ($created -and (Test-Path -LiteralPath $stage)) { Remove-Item -LiteralPath $stage }
            }
            $directory = Split-Path -Parent $directory
        }
        if (!$ready -or (Get-LauncherZone $target) -ne 0 -or (Get-FileHash -LiteralPath $target).Hash -ne $hash) {
            throw "Cannot verify local launcher. Choose a writable local directory: $target"
        }
        Write-Host "Verified local desktop launcher (audio + DualSense): $target"
    }
    Get-FileHash -LiteralPath $exe
} finally { Pop-Location }
