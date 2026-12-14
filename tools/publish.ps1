[CmdletBinding()]
param([string] $DotNet = 'dotnet')

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$web = Join-Path $root 'src/BT-Haptics.Web'
$project = Join-Path $web 'BT-Haptics.Web.csproj'
$stage = Join-Path $web 'obj/publish-root'

& $DotNet publish $project -c Release -o $stage
if ($LASTEXITCODE -ne 0) {
    throw "dotnet publish failed with exit code $LASTEXITCODE."
}

$published = Join-Path $stage 'BT-Haptics.exe'
$launcher = Join-Path $root 'BT-Haptics.exe'
if (!(Test-Path -LiteralPath $published -PathType Leaf)) {
    throw "The publish output does not contain $published."
}

if (Test-Path -LiteralPath $launcher -PathType Leaf) {
    [IO.File]::Replace($published, $launcher, [NullString]::Value)
} else {
    [IO.File]::Move($published, $launcher)
}
Write-Output $launcher
