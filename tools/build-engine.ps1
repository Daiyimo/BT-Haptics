# SPDX-License-Identifier: GPL-3.0-only
# Build distributable Rust binaries with stable paths in assertions and diagnostics.
param([switch]$ReceiverLab,[switch]$ReceiverRuntime,[string]$TargetDir)
$ErrorActionPreference = 'Stop'
$previous = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location -LiteralPath (Join-Path $PSScriptRoot '../engine')
try {
    if ($ReceiverLab -and $ReceiverRuntime) { throw 'Choose one wireless engine variant.' }
    if (!$TargetDir) { $TargetDir = if ($ReceiverLab) { 'target/receiver-lab' } elseif ($ReceiverRuntime) { 'target/receiver-runtime' } else { 'target' } }
    $target = if ([IO.Path]::IsPathRooted($TargetDir)) { [IO.Path]::GetFullPath($TargetDir) }
        else { [IO.Path]::GetFullPath((Join-Path $PWD.Path $TargetDir)) }
    $ordinary = [IO.Path]::GetFullPath((Join-Path $PWD.Path 'target'))
    if (($ReceiverLab -or $ReceiverRuntime) -and $target.TrimEnd('\','/') -ieq $ordinary) { throw 'Wireless candidate requires its own target directory.' }
    $extra = @()
    if ($ReceiverLab) { $extra += @('--features','lab-receiver-grip') }
    if ($ReceiverRuntime) { $extra += @('--features','receiver-runtime') }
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
    & cargo build --release --locked --target-dir $target @extra
    if ($LASTEXITCODE) { throw 'Release engine build failed.' }
    $binary = [Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes((Join-Path $target 'release/bt-haptics-engine.exe')))
    foreach ($path in @($env:USERPROFILE, $PWD.Path, $env:CARGO_HOME)) {
        if ($path -and ($binary.Contains($path) -or $binary.Contains($path.Replace('\','/')))) {
            throw 'A local profile or checkout path remains in the release engine.'
        }
    }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previous
    Pop-Location
}
