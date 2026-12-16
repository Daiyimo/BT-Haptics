# SPDX-License-Identifier: GPL-3.0-only
# Build distributable Rust binaries with stable paths in assertions and diagnostics.
$ErrorActionPreference = 'Stop'
$previous = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location -LiteralPath (Join-Path $PSScriptRoot '../engine')
try {
    $metadata = & cargo metadata --locked --format-version 1
    if ($LASTEXITCODE) { throw 'Cannot locate locked engine dependencies.' }
    $packages = ($metadata | ConvertFrom-Json).packages
    $flags = @('-C', 'link-arg=/Brepro')
    foreach ($package in $packages | Sort-Object name,version) {
        $source = Split-Path -Parent $package.manifest_path
        $alias = if ($package.source) { "vendor/$($package.name)-$($package.version)" } else { 'engine' }
        $flags += "--remap-path-prefix=$source=$alias"
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    & cargo build --release --locked --target-dir target
    if ($LASTEXITCODE) { throw 'Release engine build failed.' }
    $binary = [Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes((Join-Path $PWD 'target/release/bt-haptics-engine.exe')))
    foreach ($path in @($env:USERPROFILE, $PWD.Path, $env:CARGO_HOME)) {
        if ($path -and ($binary.Contains($path) -or $binary.Contains($path.Replace('\','/')))) {
            throw 'A local profile or checkout path remains in the release engine.'
        }
    }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previous
    Pop-Location
}
