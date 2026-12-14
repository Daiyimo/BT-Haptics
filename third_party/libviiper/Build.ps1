param(
    [Parameter(Mandatory)][string]$GoExe,
    [Parameter(Mandatory)][string]$ClangExe,
    [string]$OutputDirectory = (Join-Path $PSScriptRoot 'out'),
    [switch]$SkipTests
)
$ErrorActionPreference = 'Stop'
function Invoke-Checked([string]$Program, [string[]]$CommandArgs) {
    & $Program @CommandArgs
    if ($LASTEXITCODE -ne 0) { throw "$Program exited with $LASTEXITCODE" }
}
$GoExe = (Resolve-Path -LiteralPath $GoExe).ProviderPath
$ClangExe = (Resolve-Path -LiteralPath $ClangExe).ProviderPath
$version = & $GoExe version
if ($LASTEXITCODE -ne 0 -or $version -ne 'go version go1.26.5 windows/amd64') { throw 'Go 1.26.5 Windows x64 is required.' }
$patch = Join-Path $PSScriptRoot 'viiper-v0.7.0-asb14.patch'
$source = Join-Path $PSScriptRoot 'viiper-v0.7.0-source.zip'
$expectedPatch = 'A9C1CDB6D896F8A4248818BEDC6D8558363C4AF83E700D4BCF1B3599A2A40DAC'
if ((Get-FileHash -LiteralPath $patch).Hash -ne $expectedPatch) { throw 'Unexpected ASB patch SHA-256.' }
if ((Get-FileHash -LiteralPath $source).Hash -ne (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'viiper-v0.7.0-source.sha256') -Raw).Trim()) { throw 'Unexpected source archive SHA-256.' }
$output = [IO.Path]::GetFullPath($OutputDirectory)
$null = New-Item -ItemType Directory -Path $output -Force
$staging = [IO.Path]::GetFullPath((Join-Path $output ('work-' + [Guid]::NewGuid().ToString('N'))))
Expand-Archive -LiteralPath $source -DestinationPath $staging
$names = 'CC','CGO_ENABLED','GOTOOLCHAIN','GOOS','GOARCH','GOAMD64','PATH','GOMODCACHE','GOPROXY','GONOPROXY'
$previous = @{}
foreach ($name in $names) { $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }
Push-Location -LiteralPath $staging
try {
    Invoke-Checked 'git' @('init','-q')
    Invoke-Checked 'git' @('-c','core.whitespace=cr-at-eol','apply','--check','--ignore-space-change','--unidiff-zero',$patch)
    Invoke-Checked 'git' @('-c','core.whitespace=cr-at-eol','apply','--ignore-space-change','--unidiff-zero',$patch)
    $env:CC = $ClangExe
    $env:PATH = "$(Split-Path -Parent $ClangExe);$env:PATH"
    $env:CGO_ENABLED = '1'
    $env:GOTOOLCHAIN = 'local'
    $env:GOOS = 'windows'
    $env:GOARCH = 'amd64'
    $env:GOAMD64 = 'v1'
    $proxyZip = Join-Path $PSScriptRoot 'viiper-go-proxy.zip'
    $proxyHash = (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'viiper-go-proxy.sha256') -Raw).Trim()
    if ((Get-FileHash -LiteralPath $proxyZip).Hash -ne $proxyHash) { throw 'Unexpected Go dependency archive SHA-256.' }
    $proxyPath = Join-Path $staging '.bth-go-proxy'
    Expand-Archive -LiteralPath $proxyZip -DestinationPath $proxyPath
    $env:GOPROXY = ([Uri]$proxyPath).AbsoluteUri
    $env:GONOPROXY = 'none'
    $env:GOMODCACHE = Join-Path $staging '.bth-go-modcache'
    if (!$SkipTests) {
        Invoke-Checked $GoExe @('test','./device/dualsense/...','./internal/server/usb/...')
    }
    Invoke-Checked $GoExe @('build','-mod=readonly','-buildmode=c-shared','-trimpath','-buildvcs=false','-ldflags=-s -w -buildid=asb-libviiper-v0.7.0-asb14','-o',(Join-Path $output 'libVIIPER.dll'),'./lib/viiper')
    Get-FileHash -LiteralPath (Join-Path $output 'libVIIPER.dll')
    Write-Host "Exact patched source used: $staging"
}
finally {
    Pop-Location
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process') }
}
