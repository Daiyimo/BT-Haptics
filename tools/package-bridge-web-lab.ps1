# SPDX-License-Identifier: GPL-3.0-only
# Copyright (c) 2026 Daiyimo
param(
    [Parameter(Mandatory)][string]$ViiperDll,
    [string]$OutputName = 'bridge-web-lab-2026-12-14'
)
$ErrorActionPreference = 'Stop'
if ($OutputName -notmatch '^bridge-web-lab-[A-Za-z0-9-]+$') {
    throw 'OutputName must be a simple bridge-web-lab-* folder name.'
}
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$source = (Resolve-Path -LiteralPath $ViiperDll).ProviderPath
if ((Get-FileHash -LiteralPath $source).Hash -ne '93D039D85E66D3944E0B22A2B29FC82DBDA6599191BE3E36B59949C78D925177') {
    throw 'The signed older DLL or a different version is not the rebuilt asb14 DLL needed here.'
}
$dest = Join-Path $repo "artifacts/$OutputName"
Push-Location -LiteralPath $repo
try {
    dotnet publish src/BT-Haptics.Web -c Release -p:IncludeLegacyPayloads=true -p:Version=1.0.0-bridge.lab.1 -p:NuGetAudit=false -o $dest
    if ($LASTEXITCODE) { throw 'Web package failed.' }
    dotnet publish src/KunpengBridge.Preview -c Release -r win-x64 --self-contained true -p:PublishSingleFile=true -p:EnableCompressionInSingleFile=true -p:NuGetAudit=false -o $dest
    if ($LASTEXITCODE) { throw 'Preview package failed.' }
    Copy-Item -LiteralPath $source -Destination (Join-Path $dest 'libVIIPER.dll') -Force
    Copy-Item -LiteralPath 'third_party/libviiper/LICENSE.txt' -Destination (Join-Path $dest 'VIIPER-LICENSE.txt') -Force
    Copy-Item -LiteralPath 'LICENSE' -Destination (Join-Path $dest 'BT-Haptics-LICENSE.txt') -Force
    Copy-Item -LiteralPath 'docs/bridge-web-loopback-2026-12-14.md' -Destination (Join-Path $dest 'LOOPBACK-README.md') -Force
    @'
@echo off
start "" "%~dp0BT-Haptics.exe" --ds-loopback-preview "%~dp0KunpengBridge.Preview.exe"
'@ | Set-Content -LiteralPath (Join-Path $dest 'Start-Bridge-Lab.cmd') -Encoding ascii
    Get-ChildItem -LiteralPath $dest -File | Where-Object Name -ne 'SHA256SUMS.txt' | Sort-Object Name |
        ForEach-Object { '{0}  {1}' -f (Get-FileHash -LiteralPath $_.FullName).Hash, $_.Name } |
        Set-Content -LiteralPath (Join-Path $dest 'SHA256SUMS.txt') -Encoding ascii
    Write-Host "Local-only preview: $dest"
}
finally { Pop-Location }
