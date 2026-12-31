# SPDX-License-Identifier: GPL-3.0-only
# Standalone local raw observation candidate. No hardware invocation or player packaging.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$ExpectedCommit,
    [Parameter(Mandatory)][string]$OutputRoot,
    [string]$Python='python'
)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/cargo.ps1"
$root=(Resolve-Path -LiteralPath $ProjectRoot).ProviderPath
$previousOffline=$env:CARGO_NET_OFFLINE
$previousFlags=$env:CARGO_ENCODED_RUSTFLAGS
$prior=Get-BuildSourceState
if ($prior.Commit -cne $ExpectedCommit -or $prior.Dirty -ne $false) {
    throw 'Raw observation candidate requires the exact, clean committed checkout.'
}
$out=[IO.Path]::GetFullPath($OutputRoot).TrimEnd('\','/')
if (!$out -or $out -ieq $root -or
    $out.StartsWith($root.TrimEnd('\','/')+'\',[StringComparison]::OrdinalIgnoreCase) -or
    (Test-Path -LiteralPath $out)) {
    throw 'Choose a fresh output directory outside the checkout. Existing files are left untouched.'
}
$parent=(Resolve-Path -LiteralPath (Split-Path -Parent $out)).ProviderPath
if ($parent -ieq $root -or $parent.StartsWith($root.TrimEnd('\','/')+'\',[StringComparison]::OrdinalIgnoreCase)) {
    throw 'Output parent must be outside the checkout.'
}
# No reparse redirection for the selected output path. The agent should use a
# normal isolated local Temp parent, not a link, junction or network share.
for ($dir=Get-Item -LiteralPath $parent; $null -ne $dir; $dir=$dir.Parent) {
    if (($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw 'Raw build output parent has a reparse point.'
    }
}
if ($parent.StartsWith('\\')) { throw 'Raw build output must be local.' }
$out=Join-Path $parent (Split-Path -Leaf $out)
if (Test-Path -LiteralPath $out) { throw 'Output already exists.' }
New-Item -ItemType Directory -Path $out | Out-Null
$lock=Join-Path $root 'engine/Cargo.lock'
$lockHash=(Get-FileHash -LiteralPath $lock).Hash
function Confirm-Frozen {
    $state=Get-BuildSourceState
    if ($state.Commit -cne $ExpectedCommit -or $state.Dirty -ne $false -or
        (Get-FileHash -LiteralPath $lock).Hash -ne $lockHash) {
        throw 'Raw build source or locked dependencies changed.'
    }
}
function Run([string]$program,[string[]]$arguments,[string]$Log) {
    $resolved=(Get-Command $program -CommandType Application -ErrorAction Stop).Source
    $old=$ErrorActionPreference; $ErrorActionPreference='Continue'
    try { & $resolved @arguments *> $Log; $code=$LASTEXITCODE } finally { $ErrorActionPreference=$old }
    if ($code) { throw "$program failed (exit $code). See $Log" }
}
Push-Location -LiteralPath $root
try {
    $env:CARGO_NET_OFFLINE='true'
    Confirm-Frozen
    $sourceLog=Join-Path $out 'raw-source.log'
    Run $Python @('-X','utf8','-B','tools/acceptance_contract.py','raw-source') $sourceLog
    $lintLog=Join-Path $out 'raw-clippy.log'
    Run 'cargo' @('clippy','--locked','--offline','--manifest-path','engine/Cargo.toml',
          '--no-default-features','--features','lab-raw-probe','--all-targets','--','-D','warnings') $lintLog
    Confirm-Frozen
    $cargoVersion=(& cargo --version)
    if ($LASTEXITCODE) { throw 'Cannot identify Cargo toolchain.' }
    $rustVersion=(& rustc --version --verbose)
    if ($LASTEXITCODE) { throw 'Cannot identify Rust toolchain.' }
    $proof=@()
    foreach ($suffix in 'a','b') {
        $target=Join-Path $out "raw-$suffix"
        if (Test-Path -LiteralPath $target) { throw 'Raw target already exists.' }
        # Build-RustProgram uses /Brepro and remaps both workspace and locked
        # package paths. Only this single isolated feature is selected.
        Confirm-Frozen
        Build-RustProgram 'engine' $target @('--offline','--no-default-features','--features','lab-raw-probe') $target
        Confirm-Frozen
        $relative="raw-$suffix/release/bt-haptics-engine.exe"
        $file=Join-Path $out $relative
        $sha=(Get-FileHash -LiteralPath $file).Hash
        $size=(Get-Item -LiteralPath $file).Length
        $staticLog=Join-Path $out "raw-$suffix-static.log"
        # The static phase reads the bytes. It never invokes the raw entry,
        # even with an empty or invalid argument.
        Run $Python @('-X','utf8','-B','tools/acceptance_contract.py','raw-engine',$file) $staticLog
        if ((Get-FileHash -LiteralPath $file).Hash -ne $sha) { throw 'Raw engine changed during audit.' }
        $binary=[Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes($file))
        foreach ($path in @($env:USERPROFILE,$root,$env:CARGO_HOME,$out)) {
            if ($path -and ($binary.Contains($path) -or $binary.Contains($path.Replace('\','/')))) {
                throw 'Local profile, source or output path leaked into raw binary.'
            }
        }
        $proof+=@{executable=$relative;sha256=$sha;bytes=$size;staticLog=(Split-Path -Leaf $staticLog);
            staticLogSha256=(Get-FileHash -LiteralPath $staticLog).Hash}
    }
    Confirm-Frozen
    if ($proof[0].sha256 -cne $proof[1].sha256 -or $proof[0].bytes -ne $proof[1].bytes) {
        throw 'Two independent raw release targets are not byte-reproducible. Do not use either as an accepted candidate.'
    }
    foreach ($record in $proof) {
        if ((Get-FileHash -LiteralPath (Join-Path $out $record.executable)).Hash -ne $record.sha256) {
            throw 'Raw artifact changed after static acceptance.'
        }
    }
    $version=(Select-String -LiteralPath (Join-Path $root 'engine/Cargo.toml') -Pattern '^version = "([^"]+)"$').Matches.Groups[1].Value
    $manifest=Join-Path $out 'raw-engine-build-info.json'
    [ordered]@{
        schema=1;component='bt-haptics-engine';scope='standalone local raw observation candidate, not a player or release';
        commit=$ExpectedCommit;dirty=$false;version=$version;feature='lab-raw-probe';features=@('lab-raw-probe');
        defaultFeatures=$false;lockedOffline=$true;lockSha256=$lockHash;
        cargoVersion=$cargoVersion;rustVersion=@($rustVersion);reproducible=$true;nativeX64StaticVerified=$true;
        engineExecuted=$false;hardwareExecuted=$false;eligibleForPlayerOrRelease=$false;
        sourceTests='raw-source.log';sourceTestsSha256=(Get-FileHash -LiteralPath $sourceLog).Hash;
        strictClippy='raw-clippy.log';strictClippySha256=(Get-FileHash -LiteralPath $lintLog).Hash;
        builds=$proof;executable=$proof[0].executable;sha256=$proof[0].sha256;bytes=$proof[0].bytes
    } | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $manifest -Encoding utf8
    Get-Content -LiteralPath $manifest
} finally {
    $env:CARGO_NET_OFFLINE=$previousOffline
    $env:CARGO_ENCODED_RUSTFLAGS=$previousFlags
    Pop-Location
}
