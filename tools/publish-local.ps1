# SPDX-License-Identifier: GPL-3.0-only
# Personal desktop build. Does not replace the separate public release workflow.
param(
    [Parameter(Mandatory)][string]$ViiperDll,
    [string]$Version,
    [string]$LocalArtDir,
    [string]$OutputRoot,
    [switch]$DesktopCandidate,
    [switch]$InstallRoot
)
$ErrorActionPreference = 'Stop'
if ($DesktopCandidate -and $InstallRoot) { throw 'Choose either -DesktopCandidate or -InstallRoot.' }
. "$PSScriptRoot/cargo.ps1"
function Get-LauncherZone([string]$FilePath) {
    $zone = & $check zone ([uri]$FilePath).AbsoluteUri
    if ($LASTEXITCODE) { throw 'File zone check failed.' }
    return [int]$zone
}
if (!$Version) { $Version=$ProductVersion }
if ($Version -cne $ProductVersion) { throw 'Update the Cargo version before packaging.' }
if ($Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[a-zA-Z0-9.-]+)?$') { throw 'Invalid local version' }
foreach ($project in 'engine','padlink') {
    $manifest = Join-Path $ProjectRoot "$project/Cargo.toml"
    $componentVersion = (Select-String -LiteralPath $manifest -Pattern '^version = "([^"]+)"$').Matches.Groups[1].Value
    if ($componentVersion -cne $ProductVersion) { throw "$project version differs from desktop." }
}
$check=Build-WindowsChecks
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
    Build-PadLink $bridge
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
    Build-Desktop $player $bridge $LocalArtDir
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
