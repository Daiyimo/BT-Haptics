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
    $Version = "$productVersion.local.1"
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
    if ($DesktopCandidate -or $InstallRoot) {
        # A checkout may carry an inherited low integrity label. Create the new
        # file beside it and rename on the same volume, preserving normal desktop
        # file metadata. Never change the checkout ACL or the user's TEMP folder.
        $target = if ($DesktopCandidate) { $exe } else { Join-Path $PWD 'BT-Haptics.exe' }
        if ([IO.Path]::GetPathRoot($target) -ne [IO.Path]::GetPathRoot($PWD.Path)) {
            throw 'For desktop staging choose an OutputRoot on the same drive as the checkout.'
        }
        $stage = Join-Path (Split-Path -Parent $PWD.Path) ("BT-Haptics-$([guid]::NewGuid().ToString('N')).tmp")
        [IO.File]::Copy($exe, $stage)
        try {
            if ((Get-FileHash -LiteralPath $stage).Hash -ne $hash) { throw 'Staged launcher hash mismatch.' }
            [IO.File]::Move($stage, $target, $true)
        } finally {
            if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage }
        }
        if ((Get-FileHash -LiteralPath $target).Hash -ne $hash) { throw 'Desktop launcher hash mismatch.' }
        Write-Host "Installed 706D desktop launcher (audio + DualSense): $target"
        if ($IsWindows) {
            try {
                $zone = Get-LauncherZone $target
                if ($zone -eq 0) {
                    Write-Host 'Verified Windows local machine zone for the installed launcher.'
                } else {
                    Write-Warning "Windows reports zone $zone for $target. Explorer may prompt before launch. Check the installation directory."
                }
            } catch {
                Write-Warning "Unable to check the installed launcher's Windows zone: $_"
            }
        }
    }
    Get-FileHash -LiteralPath $exe
} finally { Pop-Location }
