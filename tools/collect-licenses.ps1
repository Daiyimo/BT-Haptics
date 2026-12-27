# SPDX-License-Identifier: GPL-3.0-only
param([Parameter(Mandatory)][string]$vendor, [Parameter(Mandatory)][string]$legal, [switch]$Full)
$ErrorActionPreference = 'Stop'
$vendor = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($vendor)
$legal = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($legal)
if ((Test-Path -LiteralPath $vendor) -or (Test-Path -LiteralPath $legal)) {
    throw 'Choose new vendor and licence directories to avoid stale files.'
}
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..')
try {
    if ((Test-Path -LiteralPath '.cargo/config.toml') -and (Test-Path -LiteralPath 'engine/vendor')) {
        Copy-Item -LiteralPath 'engine/vendor' -Destination $vendor -Recurse
    } else {
        $sync = @('--sync','desktop/Cargo.toml')
        if ($Full) { $sync += @('--sync','padlink/Cargo.toml') }
        & cargo vendor --locked --manifest-path engine/Cargo.toml @sync $vendor
        if ($LASTEXITCODE) { throw 'Cargo vendor failed.' }
    }
    $sysroot = & rustc --print sysroot
    if ($LASTEXITCODE) { throw 'Cannot find Rust library notices' }
    New-Item -ItemType Directory -Path $legal | Out-Null
    $crates = @(Get-ChildItem -LiteralPath $vendor -Directory)
    if (!$crates.Count) { throw 'No vendored Rust packages found.' }
    foreach ($crate in $crates) {
        $notices = @(Get-ChildItem -LiteralPath $crate.FullName -File | Where-Object Name -Match '^(LICENSE|LICENCE|COPYING|NOTICE|COPYRIGHT)')
        # r-efi publishes the full MIT grant and copyright holders in AUTHORS.
        if ($crate.Name -match '^r-efi(-[0-9].*)?$') {
            $authors = Get-Item -LiteralPath (Join-Path $crate.FullName 'AUTHORS')
            if (!(Select-String -LiteralPath $authors.FullName -Pattern '^AUTHORS-MIT:')) { throw 'Missing r-efi terms' }
            $notices += $authors
        }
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
} finally { Pop-Location }
