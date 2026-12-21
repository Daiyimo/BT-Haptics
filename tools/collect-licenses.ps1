# SPDX-License-Identifier: GPL-3.0-only
# Called from the repository root after publishing with the pinned .NET runtime.
param([string]$vendor, [string]$legal, [string]$RuntimeVersion)
$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath engine
try {
    if ((Test-Path -LiteralPath '.cargo/config.toml') -and (Test-Path -LiteralPath 'vendor')) {
        # The exported public source already contains the locked crates.
        Copy-Item -LiteralPath 'vendor' -Destination $vendor -Recurse
    } else {
        & cargo vendor --locked $vendor
        if ($LASTEXITCODE) { throw 'cargo vendor failed' }
    }
    $sysroot = & rustc --print sysroot
    if ($LASTEXITCODE) { throw 'Cannot find Rust library notices' }
} finally { Pop-Location }
New-Item -ItemType Directory -Path $legal | Out-Null
$packages = if ($env:NUGET_PACKAGES) { $env:NUGET_PACKAGES } else { Join-Path $HOME '.nuget/packages' }
foreach ($id in @('microsoft.netcore.app.runtime.win-x64','microsoft.aspnetcore.app.runtime.win-x64','microsoft.windowsdesktop.app.runtime.win-x64')) {
    $runtime = Join-Path (Join-Path $packages $id) $RuntimeVersion
    $target = Join-Path $legal $id
    New-Item -ItemType Directory -Path $target | Out-Null
    if (!(Test-Path -LiteralPath "$runtime/$id.nuspec")) { throw "Runtime package not found: $runtime" }
    Get-ChildItem -LiteralPath $runtime -File | Where-Object Name -Match '^(LICENSE|THIRD-PARTY-NOTICES)|\.nuspec$' | Copy-Item -Destination $target
}
$mit = Join-Path $legal 'microsoft.netcore.app.runtime.win-x64/LICENSE.TXT'
$asp = Join-Path $legal 'microsoft.aspnetcore.app.runtime.win-x64/LICENSE.TXT'
if (!(Test-Path -LiteralPath $asp)) { Copy-Item -LiteralPath $mit -Destination $asp }
foreach ($crate in Get-ChildItem -LiteralPath $vendor -Directory) {
    $notices = @(Get-ChildItem -LiteralPath $crate.FullName -File | Where-Object Name -Match '^(LICENSE|LICENCE|COPYING|NOTICE|COPYRIGHT)')
    if ($notices.Count -eq 0) { throw "Missing licence file: $($crate.Name)" }
    $target = Join-Path $legal "rust-$($crate.Name)"
    New-Item -ItemType Directory -Path $target | Out-Null
    $notices | Copy-Item -Destination $target
}
$rust = Join-Path $sysroot 'share/doc/rust'
$standard = New-Item -ItemType Directory -Path "$legal/rust-std"
Copy-Item -LiteralPath "$rust/COPYRIGHT-library.html" -Destination $standard
Copy-Item -LiteralPath "$rust/licenses" -Destination $standard -Recurse
Copy-Item -LiteralPath 'LICENSE','THIRD_PARTY_NOTICES.md' -Destination $legal
