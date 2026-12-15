# SPDX-License-Identifier: GPL-3.0-only
param([Parameter(Mandatory)][string]$PlayerDirectory, [string]$ExpectedVersion)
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
function Request([string]$path,[string]$json='') {
    $method=if(!$PSBoundParameters.ContainsKey('json')){[Net.Http.HttpMethod]::Get}else{[Net.Http.HttpMethod]::Post}
    $msg=[Net.Http.HttpRequestMessage]::new($method,$path)
    try{
        if($method -eq [Net.Http.HttpMethod]::Post) {
            $msg.Headers.Add('X-BT-Haptics-Request','1')
            $msg.Content=[Net.Http.StringContent]::new($json,[Text.Encoding]::UTF8,'application/json')
        }
        $res=$client.SendAsync($msg).GetAwaiter().GetResult()
        try{[pscustomobject]@{Code=[int]$res.StatusCode;Body=$res.Content.ReadAsStringAsync().GetAwaiter().GetResult();Type=[string]$res.Content.Headers.ContentType}}
        finally{$res.Dispose()}
    }finally{$msg.Dispose()}
}
$p=$null
try{
    $p=Start-Process -FilePath $app -ArgumentList '--no-browser','--port',"$port" -WindowStyle Hidden -PassThru
    $ready=$false
    for($i=0;$i -lt 120;$i++){
        if($p.HasExited){throw "Candidate exited with $($p.ExitCode)"}
        try{if((Request 'api/health').Code -eq 200){$ready=$true;break}}catch{}
        Start-Sleep -Milliseconds 125
    }
    Assert $ready 'Candidate did not open its local Web service.'
    $status=ConvertFrom-Json (Request 'api/status').Body
    Assert ($status.version -eq $ExpectedVersion) 'Not the intended public release candidate.'
    Assert ((Request 'release/').Body.Contains('class="public-release"')) 'Public UI marker missing.'
    Assert ((Request 'bridge-lab/').Code -eq 404) 'Local-only bridge lab is unexpectedly available.'
    Assert ((Request 'api/session/bridge-native' '{}').Code -eq 404) 'Native bridge API unexpectedly available.'
    Assert ((Request 'api/session/bridge-loopback' '{}').Code -eq 404) 'Bridge lab API is unexpectedly available.'
    Assert ((Request 'api/session/start' '{"pid":"5173","mode":"dualsense"}').Code -eq 400) 'DualSense was not explicitly blocked.'
    $drivers=ConvertFrom-Json (Request 'api/drivers').Body
    Assert (!$drivers.hidHideInstalled -and !$drivers.usbReady) 'Public driver availability was misreported.'
    Assert ((Request 'api/drivers/manage' '{"driver":"usb","action":"install","confirm":true}').Code -eq 404) 'Driver management route should be absent.'
    Assert ((Request 'kunpeng706d.png').Type -like 'image/png*') 'Authorized native controller image missing.'
    Assert ((Request 'ds5.png').Type -like 'image/png*') 'Authorized DualSense image missing.'
    Assert ((Request 'device-kp70c.jpg').Code -eq 404) 'Unverified device image was bundled.'
    Assert ((Request 'favicon.svg').Type -like 'image/svg+xml*') 'Generic application icon missing.'
    Assert ((Request 'game-levels.js').Body.Contains('Public community baseline')) 'Imported preset levels were unexpectedly served.'
    Assert ((Request 'api/devices').Code -eq 200) 'Native scanner failed.'
    Assert ((Request 'api/audio/render-formats').Code -eq 200) 'Bundled Rust audio probe failed.'
    Write-Host "PASS: public UI $($status.version), device enumeration, bundled Rust probe, no bridge lab or driver actions."
}finally{
    if($p){if(!$p.HasExited){$p.Kill()};$null=$p.WaitForExit(5000);$p.Dispose()}
    $client.Dispose()
}
