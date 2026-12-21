# SPDX-License-Identifier: GPL-3.0-only
param([Parameter(Mandatory)][string]$PlayerDirectory, [string]$ExpectedVersion, [switch]$Bundled)
if (!$ExpectedVersion) {
    $ExpectedVersion = ([xml](Get-Content -LiteralPath "$PSScriptRoot/../Directory.Build.props" -Raw)).Project.PropertyGroup.Version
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
        try{[pscustomobject]@{Code=[int]$res.StatusCode;Body=$res.Content.ReadAsStringAsync().GetAwaiter().GetResult();Type=[string]$res.Content.Headers.ContentType}}
        finally{$res.Dispose()}
    }finally{$msg.Dispose()}
}
$dataDir=Join-Path ([IO.Path]::GetTempPath()) ('BT-Haptics-public-release-' + [Guid]::NewGuid().ToString('N'))
$null=New-Item -ItemType Directory -Path $dataDir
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
    Assert ($status.version -eq $ExpectedVersion) 'Not the intended public release candidate.'
    $marker = if ($Bundled) { 'class="public-release bridge-native"' } else { 'class="public-release"' }
    Assert ((Request 'release/').Body.Contains($marker)) 'Unexpected default mode or isolation enabled.'
    if ($Bundled) {
        $bridge = @(Get-ChildItem -Path "$dataDir/ds-bridge/*/KunpengBridge.Preview.exe")
        Assert ($bridge.Count -eq 1) 'Bridge was not extracted.'
        foreach ($file in 'libVIIPER.dll','bt_haptics_bridge.dll') {
            Assert (Test-Path (Join-Path $bridge[0].DirectoryName $file)) "Missing $file"
        }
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
    Assert ((Request 'kunpeng706d.png').Type -like 'image/png*') 'Authorized native controller image missing.'
    Assert ((Request 'ds5.png').Type -like 'image/png*') 'Authorized DualSense image missing.'
    Assert ((Request 'device-kp70c.jpg').Code -eq 404) 'Unverified device image was bundled.'
    Assert ((Request 'favicon.svg').Type -like 'image/svg+xml*') 'Generic application icon missing.'
    Assert ((Request 'favicon.ico').Type -like 'image/x-icon*') 'Embedded tray icon missing.'
    Assert ((Request 'game-levels.js').Body.Contains('Public community baseline')) 'Imported preset levels were unexpectedly served.'
    Assert ((Request 'api/devices').Code -eq 200) 'Native scanner failed.'
    Assert ((Request 'api/audio/render-formats').Code -eq 200) 'Bundled Rust audio probe failed.'
    Write-Host "PASS: public UI $($status.version), device enumeration, bundled Rust probe, expected launch mode, local API token enforced."
}finally{
    if($p){if(!$p.HasExited){$p.Kill()};$null=$p.WaitForExit(5000);$p.Dispose()}
    $client.Dispose()
    [Environment]::SetEnvironmentVariable('BT_HAPTICS_DATA_DIR',$previousDataDir,'Process')
    try{Remove-Item -LiteralPath $dataDir -Recurse -Force -ErrorAction Stop}catch{Write-Warning "Could not remove test data directory: $dataDir"}
}
