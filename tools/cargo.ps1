# SPDX-License-Identifier: GPL-3.0-only
$ProjectRoot = Split-Path -Parent $PSScriptRoot
$ProductVersion = (Select-String -Path "$ProjectRoot/desktop/Cargo.toml" -Pattern '^version = "([^"]+)"$').Matches.Groups[1].Value

function Build-WindowsChecks {
    $folder = Join-Path $ProjectRoot 'artifacts/build-tools'
    New-Item -Path $folder -ItemType Directory -Force | Out-Null
    & rustc --edition 2024 "$PSScriptRoot/win_check.rs" -o "$folder/win_check.exe"
    if ($LASTEXITCODE) { throw 'Could not build Windows checks.' }
    return "$folder/win_check.exe"
}
function Build-RustProgram([string]$Project, [string]$Target, [string[]]$Extra = @()) {
    $manifest = "$ProjectRoot/$Project/Cargo.toml"
    $prior = $env:CARGO_ENCODED_RUSTFLAGS
    try {
        $meta = & cargo metadata --manifest-path $manifest --locked --format-version 1
        if ($LASTEXITCODE) { throw 'Locked Rust metadata unavailable.' }
        $flags = @('-C','link-arg=/Brepro',"--remap-path-prefix=$ProjectRoot=bt")
        foreach ($pkg in ($meta | ConvertFrom-Json).packages) {
            if (!$pkg.source -and $pkg.version -ne $ProductVersion) { throw 'Cargo versions do not match.' }
            $path = Split-Path -Parent $pkg.manifest_path
            $flags += "--remap-path-prefix=$path=$($pkg.name)-$($pkg.version)"
        }
        $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
        & cargo build --locked --release --manifest-path $manifest --target-dir "$ProjectRoot/$Project/target" @Extra
        if ($LASTEXITCODE) { throw "Rust build failed for $Project." }
    } finally { $env:CARGO_ENCODED_RUSTFLAGS = $prior }
    New-Item -ItemType Directory -Path $Target -Force | Out-Null
}
function Build-PadLink([string]$Destination) {
    Build-RustProgram padlink $Destination
    Copy-Item -LiteralPath "$ProjectRoot/padlink/target/release/padlink.exe" -Destination "$Destination/KunpengBridge.Preview.exe" -Force
    Copy-Item -LiteralPath "$ProjectRoot/engine/target/release/bt_haptics_bridge.dll" -Destination $Destination -Force
}
function Build-Desktop([string]$Destination,[string]$BridgeDir,[string]$Art,[switch]$Lab) {
    $before=@{}
    foreach ($key in 'BT_EMBED_ENGINE','BT_EMBED_PAD','BT_EMBED_VIIPER','BT_EMBED_MAP_DLL','BT_LOCAL_ART') {
        $before[$key]=[Environment]::GetEnvironmentVariable($key)
        [Environment]::SetEnvironmentVariable($key,$null)
    }
    try {
        $env:BT_EMBED_ENGINE="$ProjectRoot/engine/target/release/bt-haptics-engine.exe"
        $features=@()
        if ($Lab) { $features+='lab' }
        if ($BridgeDir) {
            $features+='full'
            $env:BT_EMBED_PAD=Join-Path $BridgeDir 'KunpengBridge.Preview.exe'
            $env:BT_EMBED_VIIPER=Join-Path $BridgeDir 'libVIIPER.dll'
            $env:BT_EMBED_MAP_DLL=Join-Path $BridgeDir 'bt_haptics_bridge.dll'
        }
        if ($Art) {
            $features+='local-art'
            $env:BT_LOCAL_ART=(Resolve-Path -LiteralPath $Art).ProviderPath
        }
        $extra=@('--bin','BT-Haptics')
        if ($features.Count) { $extra+=@('--features',($features -join ',')) }
        Build-RustProgram desktop $Destination $extra
        Copy-Item -LiteralPath "$ProjectRoot/desktop/target/release/BT-Haptics.exe" -Destination $Destination -Force
    } finally {
        foreach ($key in $before.Keys) { [Environment]::SetEnvironmentVariable($key,$before[$key]) }
    }
}
