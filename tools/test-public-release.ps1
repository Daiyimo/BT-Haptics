# SPDX-License-Identifier: GPL-3.0-only
param([Parameter(Mandatory)][string]$PlayerDirectory, [string]$ExpectedVersion, [switch]$Bundled, [switch]$ArtworkOnly)
if (!$ExpectedVersion) {
    . "$PSScriptRoot/cargo.ps1"
    $ExpectedVersion = $ProductVersion
}
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Net.Http
$root=(Resolve-Path -LiteralPath $PlayerDirectory).ProviderPath
$app=Join-Path $root 'BT-Haptics.exe'
if (Get-Process -Name BT-Haptics -ErrorAction SilentlyContinue) { throw 'Close the current BT-Haptics from its tray before testing the candidate.' }
function Assert([bool]$passed,[string]$message){ if(!$passed){throw $message} }
$listener=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
$listener.Start()
try {$port=$listener.LocalEndpoint.Port} finally {$listener.Stop()}
$handler=[Net.Http.HttpClientHandler]::new()
$handler.UseProxy=$false
$client=[Net.Http.HttpClient]::new($handler)
$client.BaseAddress=[Uri]"http://127.0.0.1:$port/"
$client.Timeout=[TimeSpan]::FromSeconds(4)
$script:token=''
function Request([string]$path,[string]$json='',[switch]$NoToken) {
    $method=if(!$PSBoundParameters.ContainsKey('json')){[Net.Http.HttpMethod]::Get}else{[Net.Http.HttpMethod]::Post}
    $msg=[Net.Http.HttpRequestMessage]::new($method,$path)
    try{
        if($method -eq [Net.Http.HttpMethod]::Post) {
            $msg.Headers.Add('X-BT-Haptics-Request','1')
            $msg.Content=[Net.Http.StringContent]::new($json,[Text.Encoding]::UTF8,'application/json')
        }
        if(!$NoToken -and $path -like 'api/*' -and $path -ne 'api/health' -and $script:token) {
            $msg.Headers.Add('X-BT-Haptics-Token',$script:token)
        }
        $res=$client.SendAsync($msg).GetAwaiter().GetResult()
        try{[pscustomobject]@{Code=[int]$res.StatusCode;Body=$res.Content.ReadAsStringAsync().GetAwaiter().GetResult();Bytes=$res.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();Type=[string]$res.Content.Headers.ContentType}}
        finally{$res.Dispose()}
    }finally{$msg.Dispose()}
}
# The .svg alias is intentionally served as the *same ICO* in public
# builds (no local-art). Never restore a generic controller SVG as an icon.
function Assert-PublicArtwork {
    $iconPath=Join-Path $PSScriptRoot '../src/BT-Haptics.Web/tray.ico'
    $expected=[Convert]::ToBase64String([IO.File]::ReadAllBytes($iconPath))
    Assert ($expected.Length -gt 0) 'Checked-in launcher/tray icon is empty.'
    foreach ($path in 'app-icon.ico','favicon.ico','favicon.svg') {
        $icon=Request $path
        Assert ($icon.Code -eq 200 -and $icon.Type -ceq 'image/x-icon') "Launcher icon $path missing or incorrect MIME."
        Assert ([Convert]::ToBase64String([byte[]]$icon.Bytes) -ceq $expected) "Launcher icon $path differs from the checked-in tray.ico."
        Write-Host "PASS: $path HTTP $($icon.Code), $($icon.Type), $($icon.Bytes.Length) exact tray.ico bytes."
    }
    foreach ($path in 'kunpeng706d.png','ds5.png') {
        $image=Request $path
        Assert ($image.Code -eq 200 -and $image.Type -like 'image/png*') "Authorized controller image $path missing."
    }
    foreach ($path in 'device-kp70c.jpg','public-pad.svg','flydigi-apex5-generic.svg') {
        Assert ((Request $path).Code -eq 404) "Unverified or generic controller art $path was bundled."
        Write-Host "PASS: $path HTTP 404 (no generic or unverified controller art)."
    }
}
$tempRoot=(Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).ProviderPath.TrimEnd([char[]]@('\','/'))
$dataDir=Join-Path $tempRoot ('BT-Haptics-public-release-' + [Guid]::NewGuid().ToString('N'))
$null=New-Item -ItemType Directory -Path $dataDir
# This smoke test never needs to wake the real computer/controller.
[IO.File]::WriteAllText((Join-Path $dataDir 'app-options.json'), '{"keepAwake":false,"startAtLogin":false}', [Text.UTF8Encoding]::new($false))
$previousDataDir=$env:BT_HAPTICS_DATA_DIR
$tokenFile=Join-Path $dataDir 'api-token.txt'
$p=$null
try{
    $env:BT_HAPTICS_DATA_DIR=$dataDir
    $start = [Diagnostics.ProcessStartInfo]::new($app, "--no-browser --port $port")
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.WindowStyle = 'Hidden'
    $p = [Diagnostics.Process]::Start($start)
    $ready=$false
    for($i=0;$i -lt 120;$i++){
        if($p.HasExited){throw "Candidate exited with $($p.ExitCode)"}
        try{if((Request 'api/health').Code -eq 200){$ready=$true;break}}catch{}
        Start-Sleep -Milliseconds 125
    }
    Assert $ready 'Candidate did not open its local Web service.'
    # Optional strictly local software-only check: no status, device/audio
    # probes, driver or session requests. CI calls the full default audit.
    if ($ArtworkOnly) {
        Assert-PublicArtwork
        Write-Host 'PASS: public artwork only (not the full public release audit; no device/audio or driver checks).'
        return
    }
    for($i=0;$i -lt 80;$i++){
        if(Test-Path -LiteralPath $tokenFile){
            try{$candidateToken=(Get-Content -LiteralPath $tokenFile -Raw -ErrorAction Stop).Trim()}catch{$candidateToken=''}
            if($candidateToken){$script:token=$candidateToken;break}
            if($p.HasExited){throw "Candidate exited with $($p.ExitCode)"}
            if($i -eq 79){break}
        }
        if($p.HasExited){throw "Candidate exited with $($p.ExitCode)"}
        Start-Sleep -Milliseconds 100
    }
    Assert (-not [string]::IsNullOrWhiteSpace($script:token)) 'Candidate did not publish its local API token.'
    Assert ((Request 'api/health' -NoToken).Code -eq 200) 'Health endpoint must stay anonymous.'
    Assert ((Request 'api/status' -NoToken).Code -eq 401) 'Web API accepted a request without the local token.'
    Assert ((Request 'api/status').Code -eq 200) 'Web API rejected the local token.'
    $status=ConvertFrom-Json (Request 'api/status').Body
    Assert ($status.version -ceq $ExpectedVersion) 'Not the intended public release candidate.'
    $marker = if ($Bundled) { 'class="public-release bridge-native"' } else { 'class="public-release"' }
    Assert ((Request 'release/').Body.Contains($marker)) 'Unexpected default mode or isolation enabled.'
    if ($Bundled) {
        $bridge = @(Get-ChildItem -Path "$dataDir/ds-bridge/*/KunpengBridge.Preview.exe")
        Assert ($bridge.Count -eq 1) 'Bridge was not extracted.'
        Assert (Test-Path (Join-Path $bridge[0].DirectoryName 'libVIIPER.dll')) 'Missing libVIIPER.dll'
    }
    Assert ((Request 'bridge-lab/').Code -eq 404) 'Local-only bridge lab is unexpectedly available.'
    Assert ((Request 'api/session/bridge-native' '{}').Code -eq 404) 'Native bridge API unexpectedly available.'
    Assert ((Request 'api/session/bridge-loopback' '{}').Code -eq 404) 'Bridge lab API is unexpectedly available.'
    Assert ((Request 'api/session/start' '{"pid":"5173","mode":"dualsense"}' -NoToken).Code -eq 401) 'Session API accepted an unauthenticated request.'
    Assert ((Request 'api/session/start' '{"pid":"5173","mode":"dualsense"}').Code -eq 400) 'DualSense was not explicitly blocked.'
    if (!$Bundled) {
        $drivers=ConvertFrom-Json (Request 'api/drivers').Body
        Assert (!$drivers.hidHideInstalled -and !$drivers.usbReady) 'Public driver availability was misreported.'
        Assert ((Request 'api/drivers/manage' '{"driver":"usb","action":"install","confirm":true}').Code -eq 404) 'Driver management route should be absent.'
    }
    Assert-PublicArtwork
    Assert ((Request 'game-levels.js').Body.Contains('Public community baseline')) 'Imported preset levels were unexpectedly served.'
    Assert ((Request 'api/devices').Code -eq 200) 'Native scanner failed.'
    Assert ((Request 'api/audio/render-formats').Code -eq 200) 'Bundled Rust audio probe failed.'
    Write-Host "PASS: public UI $($status.version), device enumeration, bundled Rust probe, expected launch mode, local API token enforced."
}finally{
    if($p){if(!$p.HasExited){$p.Kill()};$null=$p.WaitForExit(5000);$p.Dispose()}
    $client.Dispose()
    [Environment]::SetEnvironmentVariable('BT_HAPTICS_DATA_DIR',$previousDataDir,'Process')
    try {
        $resolved=(Resolve-Path -LiteralPath $dataDir -ErrorAction Stop).ProviderPath
        $item=Get-Item -LiteralPath $resolved -ErrorAction Stop
        if ($resolved -ine $dataDir -or [IO.Path]::GetDirectoryName($resolved) -ine $tempRoot -or
            $item.Name -cnotmatch '^BT-Haptics-public-release-[0-9a-f]{32}$' -or
            !$item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Unsafe test data cleanup path.'
        }
        Remove-Item -LiteralPath $resolved -Recurse -Force -ErrorAction Stop
    } catch { Write-Warning "Could not remove test data directory: $dataDir" }
}
