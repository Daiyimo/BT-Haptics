# SPDX-License-Identifier: GPL-3.0-only
# Copyright (c) 2026 Daiyimo
param(
    [Parameter(Mandatory)][string]$ViiperDll,
    [string]$OutputName = 'bridge-web-lab-local',
    [string]$Python = 'python'
)
$ErrorActionPreference = 'Stop'
if ($OutputName -notmatch '^bridge-web-lab-[A-Za-z0-9-]+$') {
    throw 'OutputName must be a simple bridge-web-lab-* folder name.'
}
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$source = (Resolve-Path -LiteralPath $ViiperDll).ProviderPath
$expectedHashes = @(
    '6BBB42AD59D633EC48744DBF373DCBFAB323C9A338921BC0CA3D6C92332FB8B3'
)
if ((Get-FileHash -LiteralPath $source).Hash -notin $expectedHashes) {
    throw 'Expected the Go 1.26.12 rebuilt asb14 libVIIPER.dll. See third_party/libviiper/README.md.'
}
$dest = Join-Path $repo "artifacts/$OutputName"
if (Test-Path -LiteralPath $dest) { throw "Use a new output directory: $dest" }
Push-Location -LiteralPath $repo
try {
    & ./tools/build-engine.ps1
    dotnet publish src/BT-Haptics.Web -c Release -p:UsePrebuiltRust=true -p:EnableBridgeLab=true -p:RuntimeFrameworkVersion=10.0.16 -o $dest
    if ($LASTEXITCODE) { throw 'Web package failed.' }
    $audit = "$dest-verification"
    & $Python tools/public_release.py audit "$dest/BT-Haptics.exe" $audit
    if ($LASTEXITCODE) { throw 'Unexpected Web payload.' }
    dotnet run --project tools/PublicBundleAudit -c Release -- $audit engine/target/release/bt-haptics-engine.exe
    if ($LASTEXITCODE) { throw 'Unexpected embedded resource.' }
    dotnet publish src/KunpengBridge.Preview -c Release -p:UsePrebuiltRust=true -r win-x64 --self-contained true -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true -p:EnableCompressionInSingleFile=true -p:RuntimeFrameworkVersion=10.0.16 -o $dest
    if ($LASTEXITCODE) { throw 'Preview package failed.' }
    & "$dest/KunpengBridge.Preview.exe" --self-test
    if ($LASTEXITCODE) { throw 'Feedback self-test failed.' }
    & "$dest/KunpengBridge.Preview.exe" --test-output "$repo/engine/target/release/bt-haptics-engine.exe"
    if ($LASTEXITCODE) { throw 'Native IPC dry run failed.' }
    Copy-Item -LiteralPath $source -Destination (Join-Path $dest 'libVIIPER.dll') -Force
    Copy-Item -LiteralPath 'third_party/libviiper/LICENSE.txt' -Destination (Join-Path $dest 'VIIPER-LICENSE.txt') -Force
    Copy-Item -LiteralPath 'third_party/libviiper/licenses' -Destination "$dest/libviiper" -Recurse
    Copy-Item -LiteralPath 'third_party/libviiper/README.md','third_party/libviiper/LICENSE.txt' -Destination "$dest/libviiper"
    $noticeDir = New-Item -ItemType Directory -Path "$dest/go-licenses"
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::OpenRead("$repo/third_party/libviiper/viiper-go-sources.zip")
    try {
        foreach ($entry in $archive.Entries) {
            if ($entry.Name -notin 'LICENSE','NOTICE','PATENTS') { continue }
            $name = $entry.FullName -replace '[^A-Za-z0-9.-]', '_'
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $noticeDir.FullName $name))
        }
    } finally { $archive.Dispose() }
    Copy-Item -LiteralPath 'LICENSE' -Destination (Join-Path $dest 'BT-Haptics-LICENSE.txt') -Force
    @'
@echo off
start "" "%~dp0BT-Haptics.exe" --ds-loopback-preview "%~dp0KunpengBridge.Preview.exe"
'@ | Set-Content -LiteralPath (Join-Path $dest 'Start-Bridge-Lab.cmd') -Encoding ascii
    (Get-Content -LiteralPath "$dest/Start-Bridge-Lab.cmd") -replace '--ds-loopback-preview','--ds-native-preview' |
        Set-Content -LiteralPath "$dest/Start-Native-Preview.cmd" -Encoding ascii
    (Get-Content -LiteralPath "$dest/Start-Bridge-Lab.cmd") -replace '--ds-loopback-preview','--ds-isolated-preview' |
        Set-Content -LiteralPath "$dest/Start-Isolated-Preview.cmd" -Encoding ascii
    @('@echo off','"%~dp0KunpengBridge.Preview.exe" --recover-isolation','pause') |
        Set-Content -LiteralPath "$dest/Recover-Isolation.cmd" -Encoding ascii
    Copy-Item -LiteralPath 'THIRD_PARTY_NOTICES.md','CHANGELOG.md' -Destination $dest
    Copy-Item -LiteralPath 'docs/open-bridge.md' -Destination (Join-Path $dest 'OPEN-BRIDGE.md')
    Get-ChildItem -LiteralPath $dest -File -Recurse | Where-Object Name -ne 'SHA256SUMS.txt' | Sort-Object FullName |
        ForEach-Object { '{0}  {1}' -f (Get-FileHash -LiteralPath $_.FullName).Hash, $_.FullName.Substring($dest.Length + 1) } |
        Set-Content -LiteralPath (Join-Path $dest 'SHA256SUMS.txt') -Encoding ascii
    Write-Host "Local-only preview: $dest"
}
finally { Pop-Location }
