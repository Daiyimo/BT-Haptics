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
    $feature = $null
    if ($ReceiverLab) { $feature='lab-receiver-grip' }
    if ($ReceiverRuntime) { $feature='receiver-runtime' }
    if ($feature) {
        $extra += @('--features',$feature)
        # A candidate manifest describes an actual clean source build, never
        # infers source identity from an externally supplied image or marker.
        $sourceCommit=git rev-parse --verify HEAD
        if ($LASTEXITCODE) { throw 'Cannot identify wireless candidate source.' }
        $sourceDirty=[bool](git status --porcelain)
        if ($LASTEXITCODE -or $sourceDirty) { throw 'Wireless candidate link requires clean committed source.' }
        $version=(Select-String -LiteralPath Cargo.toml -Pattern '^version = "([^"]+)"$').Matches.Groups[1].Value
    }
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
    if ($feature) {
        $endCommit=git rev-parse --verify HEAD
        if ($LASTEXITCODE -or $endCommit -ne $sourceCommit) { throw 'Wireless engine source changed during build.' }
        $endDirty=[bool](git status --porcelain)
        if ($LASTEXITCODE -or $endDirty) { throw 'Wireless engine source changed during build.' }
        $file=Join-Path $target 'release/bt-haptics-engine.exe'
        [ordered]@{schema=1;commit=$sourceCommit;dirty=$false;version=$version;feature=$feature;
            executable='release/bt-haptics-engine.exe';sha256=(Get-FileHash -LiteralPath $file).Hash;
            bytes=(Get-Item -LiteralPath $file).Length
        } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $target 'receiver-engine-build-info.json') -Encoding utf8
    }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previous
    Pop-Location
}
