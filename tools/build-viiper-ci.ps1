# SPDX-License-Identifier: GPL-3.0-only
param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference = 'Stop'
$dir = New-Item -ItemType Directory -Path $Destination
function Expand-Toolchain([string]$url, [string]$digest) {
    $archive = Join-Path $dir ([IO.Path]::GetFileName($url))
    Invoke-WebRequest -Uri $url -OutFile $archive -MaximumRetryCount 3
    if ((Get-FileHash -LiteralPath $archive).Hash -ne $digest) { throw "Unexpected digest for $archive" }
    [IO.Compression.ZipFile]::ExtractToDirectory($archive, $dir.FullName)
}
Expand-Toolchain 'https://go.dev/dl/go1.26.12.windows-amd64.zip' '9C7CCEFACCC9865CC5493FB02F6EDDC053D45ACBC6E86F30AB6C400613D7FCF4'
Expand-Toolchain 'https://github.com/mstorsjo/llvm-mingw/releases/download/20260826/llvm-mingw-20260826-ucrt-x86_64.zip' 'AE601F4E0F72BBDF441AD2DF8BB16F037E2E9251559EA6B37B4057AEF39C06C3'
$llvm = Join-Path $dir 'llvm-mingw-20260826-ucrt-x86_64'
$licenses = "$PSScriptRoot/../third_party/libviiper/licenses"
foreach ($entry in @(@("$dir/go/LICENSE","Go-LICENSE.txt"), @("$llvm/LICENSE.TXT","LLVM-LICENSE.txt"),
        @("$llvm/x86_64-w64-mingw32/share/mingw32/COPYING.MinGW-w64-runtime.txt","COPYING.MinGW-w64-runtime.txt"))) {
    if ((Get-FileHash $entry[0]).Hash -ne (Get-FileHash "$licenses/$($entry[1])").Hash) { throw 'Toolchain license mismatch' }
}
& "$PSScriptRoot/../third_party/libviiper/Build.ps1" -GoExe "$dir/go/bin/go.exe" -ClangExe "$llvm/bin/clang.exe" -OutputDirectory "$dir/out"
