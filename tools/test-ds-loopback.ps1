# SPDX-License-Identifier: GPL-3.0-only
# Copyright (c) 2026 Daiyimo
param([Parameter(Mandatory)][string]$Candidate, [switch]$TestWorkerStall)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Net.Http
$script:token = ''
$dir = (Resolve-Path -LiteralPath $Candidate).ProviderPath
$app = Join-Path $dir 'BT-Haptics.exe'
$tool = Join-Path $dir 'KunpengBridge.Preview.exe'
$dll = Join-Path $dir 'libVIIPER.dll'
if (Get-Process -Name BT-Haptics -ErrorAction SilentlyContinue) {
    throw 'Close BT-Haptics through the tray before running this standalone integration test.'
}
function Assert([bool]$condition, [string]$message) {
    if (!$condition) { throw $message }
}
function Stop-Owned($process) {
    if (!$process) { return }
    if (!$process.HasExited) { $process.Kill() }
    if (!$process.WaitForExit(5000)) { throw 'The process created by this test did not exit.' }
    $dataDir = $process.PSObject.Properties['BTDataDir']
    $process.Dispose()
    if ($dataDir) {
        try { Remove-Item -LiteralPath $dataDir.Value -Recurse -Force -ErrorAction Stop }
        catch { Write-Warning "Could not remove test data directory: $($dataDir.Value)" }
    }
}
function Invoke-LocalHttp([string]$path, [string]$method = 'GET', [hashtable]$headers = @{}, [string]$body = '', [switch]$NoToken) {
    $handler = [Net.Http.HttpClientHandler]::new()
    $handler.UseProxy = $false
    $handler.AllowAutoRedirect = $false
    $client = [Net.Http.HttpClient]::new($handler)
    $client.Timeout = [TimeSpan]::FromSeconds(3)
    $request = [Net.Http.HttpRequestMessage]::new([Net.Http.HttpMethod]::new($method), "$base/$path")
    try {
        $requestHeaders = @{}
        foreach ($key in $headers.Keys) { $requestHeaders[$key] = $headers[$key] }
        if (!$NoToken -and $script:token -and $path -like 'api/*' -and $path -ne 'api/health' -and !$requestHeaders.ContainsKey('X-BT-Haptics-Token')) {
            $requestHeaders['X-BT-Haptics-Token'] = $script:token
        }
        foreach ($key in $requestHeaders.Keys) {
            if (!$request.Headers.TryAddWithoutValidation([string]$key, [string]$requestHeaders[$key])) {
                throw "Could not set request header: $key"
            }
        }
        if ($method -eq 'POST') {
            $request.Content = [Net.Http.StringContent]::new($body, [Text.Encoding]::UTF8, 'application/json')
        }
        $response = $client.SendAsync($request).GetAwaiter().GetResult()
        try {
            [pscustomobject]@{
                StatusCode = [int]$response.StatusCode
                Content = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult()
            }
        } finally { $response.Dispose() }
    } finally { $request.Dispose(); $client.Dispose() }
}
function Get-LocalJson([string]$path) {
    $response = Invoke-LocalHttp $path
    if ($response.StatusCode -ne 200) {
        throw "HTTP $($response.StatusCode) for $path"
    }
    ConvertFrom-Json -InputObject $response.Content
}
function Start-App([bool]$lab, [string]$mode = '--ds-loopback-preview') {
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $listener.Start()
    try { $script:port = $listener.LocalEndpoint.Port } finally { $listener.Stop() }
    $options = @('--no-browser', '--port', "$port")
    if ($lab) { $options += @($mode, ('"' + $tool + '"')) }
    $dataDir = Join-Path ([IO.Path]::GetTempPath()) ('BT-Haptics-ds-loopback-' + [Guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory -Path $dataDir
    $previousDataDir = $env:BT_HAPTICS_DATA_DIR
    $script:token = ''
    $p = $null
    try {
        $env:BT_HAPTICS_DATA_DIR = $dataDir
        try {
            $p = Start-Process -FilePath $app -ArgumentList $options -WindowStyle Hidden -PassThru
        } finally {
            [Environment]::SetEnvironmentVariable('BT_HAPTICS_DATA_DIR', $previousDataDir, 'Process')
        }
        $p | Add-Member -NotePropertyName BTDataDir -NotePropertyValue $dataDir
        $script:base = "http://127.0.0.1:$port"
        $tokenFile = Join-Path $dataDir 'api-token.txt'
        $ready = $false
        $lastError = $null
        for ($i=0; $i -lt 80; $i++) {
            if ($p.HasExited) { throw "Test app exited with $($p.ExitCode)." }
            try {
                if ((Get-LocalJson 'api/health').ok) { $ready = $true; break }
            } catch { $lastError = $_ }
            Start-Sleep -Milliseconds 100
        }
        if (!$ready) {
            if ($lastError) { throw $lastError }
            throw 'The local Web service was not ready.'
        }
        for ($i=0; $i -lt 80; $i++) {
            if (Test-Path -LiteralPath $tokenFile) {
                try { $token = (Get-Content -LiteralPath $tokenFile -Raw -ErrorAction Stop).Trim() } catch { $token = '' }
                if ($token) { $script:token = $token; return $p }
            }
            if ($p.HasExited) { throw "Test app exited with $($p.ExitCode)." }
            Start-Sleep -Milliseconds 100
        }
        throw 'The test app did not publish its local API token.'
    } catch {
        if ($p) { Stop-Owned $p }
        if (Test-Path -LiteralPath $dataDir) { Remove-Item -LiteralPath $dataDir -Recurse -Force -ErrorAction SilentlyContinue }
        throw
    }
}
$header = @{'X-BT-Haptics-Request'='1'}
function Submit([string]$path,[string]$body,$headers=$header) {
    Invoke-LocalHttp $path 'POST' $headers $body
}
function Wait-Stage([string]$stage) {
    for ($i=0; $i -lt 80; $i++) {
        $s=Get-LocalJson 'api/session'
        if ($s.dualSenseStage -eq $stage) { return $s }
        if ($s.state -eq 'error') { throw "Unexpected bridge error: $($s.message)" }
        Start-Sleep -Milliseconds 100
    }
    throw "Stage not reached: $stage"
}
function Remove-Loopback($session) {
    $response = Submit 'api/session/stop' (@{sessionId=[string]$session.sessionId} | ConvertTo-Json -Compress)
    Assert ($response.StatusCode -eq 200) 'Expected the current session stop request to succeed.'
    $ended = Wait-Stage 'loopback-stopped'
    Assert (!$ended.running -and $ended.state -eq 'stopped') 'A clean stop must be acknowledged.'
}
$p = Start-App $false
try {
    Assert ((Invoke-LocalHttp 'api/health' 'GET' @{} '' -NoToken).StatusCode -eq 200) 'Health endpoint must stay anonymous.'
    Assert ((Invoke-LocalHttp 'api/session' 'GET' @{} '' -NoToken).StatusCode -eq 401) 'Expected the Web API to reject requests without the local token.'
    Assert ((Invoke-LocalHttp 'api/session').StatusCode -eq 200) 'Expected the local token to authorize session status.'
    Assert ((Invoke-LocalHttp 'api/session/start' 'POST' $header '{}' -NoToken).StatusCode -eq 401) 'Expected the Web API to reject unauthenticated POST requests.'
    Assert ((Invoke-LocalHttp 'bridge-lab/').StatusCode -eq 404) 'Lab page enabled by default.'
    Assert ((Submit 'api/session/bridge-loopback' '{}').StatusCode -eq 404) 'Lab start API enabled by default.'
} finally { Stop-Owned $p }
foreach ($mode in '--ds-native-preview','--ds-isolated-preview') {
    $p = Start-App $true $mode
    try {
        $page = Invoke-LocalHttp 'release/'
        Assert ($page.StatusCode -eq 200 -and $page.Content.Contains('class="public-release bridge-native')) 'Native page missing.'
        Assert ($page.Content.Contains('bridge-isolated') -eq ($mode -eq '--ds-isolated-preview')) 'Isolation mode mismatch.'
        Assert ((Submit 'api/session/bridge-loopback' '{}').StatusCode -eq 404) 'Unexpected software endpoint.'
        Assert ((Submit 'api/session/start' '{"mode":"dualsense","pid":"5173"}').StatusCode -eq 400) 'Device selection missing.'
        Assert ((Submit 'api/session/start' '{"mode":"dualsense","deviceId":"fake"}').StatusCode -eq 400) 'PID missing.'
        Assert ((Submit 'api/session/start' '{"mode":"dualsense","pid":"5173","deviceId":"fake"}').StatusCode -eq 428) 'Profile version missing.'
    } finally { Stop-Owned $p }
}
$p = Start-App $true
try {
    Assert ((Submit 'api/session/bridge-native' '{}').StatusCode -eq 404) 'Native output exposed in software mode.'
    $page = Invoke-LocalHttp 'bridge-lab/'
    Assert ($page.StatusCode -eq 200 -and $page.Content.Contains('api/session/bridge-loopback')) 'Lab page missing.'
    Assert ((Submit 'api/session/bridge-loopback' '{}' @{}).StatusCode -eq 403) 'Mutation marker missing but accepted.'
    $foreign = @{'X-BT-Haptics-Request'='1'; Origin='http://example.invalid'}
    Assert ((Submit 'api/session/bridge-loopback' '{}' $foreign).StatusCode -eq 403) 'Foreign origin was accepted.'
    Assert ((Submit 'api/session/bridge-loopback' '{}').StatusCode -eq 200) 'Lab failed to start.'
    $s = Wait-Stage 'loopback-ready'
    Assert ($s.running -and !$s.padBound -and !$s.virtualReportRateHz) 'Lab falsely reported hardware or real report rate.'
    Assert ((Submit 'api/session/bridge-loopback' '{}').StatusCode -eq 409) 'Concurrent bridge start was accepted.'
    $missing = Submit 'api/session/stop' '{}'
    Assert ($missing.StatusCode -eq 400) "Missing session ID: expected HTTP 400, got $($missing.StatusCode)."
    $invalid = Submit 'api/session/stop' '{"sessionId":"not-a-guid"}'
    Assert ($invalid.StatusCode -eq 400) "Malformed session ID: expected HTTP 400, got $($invalid.StatusCode)."
    Remove-Loopback $s
    Assert ((Submit 'api/session/bridge-loopback' '{}').StatusCode -eq 200) 'Cannot restart after cleanup.'
    $current = Wait-Stage 'loopback-ready'
    Assert ($s.sessionId -ne $current.sessionId) 'Restart did not create a new session ID.'
    # Serialize the ID explicitly as a JSON string on every PowerShell edition.
    $body = ConvertTo-Json -InputObject @{sessionId=[string]$s.sessionId} -Compress
    $stale = Submit 'api/session/stop' $body
    Assert ($stale.StatusCode -eq 409) "Stale session ID: expected HTTP 409, got $($stale.StatusCode)."
    $after = Get-LocalJson 'api/session'
    Assert ($after.running -and $after.sessionId -eq $current.sessionId) 'A rejected stale ID affected the current session.'
    Write-Host ("PASS: stop ID cases missing={0}, malformed={1}, stale={2}" -f $missing.StatusCode,$invalid.StatusCode,$stale.StatusCode)
    Remove-Loopback $current
    $nt = $null
    if ($TestWorkerStall) {
        if (!('BridgeLabTest.NativeThread' -as [type])) {
            Add-Type @"
using System;
using System.Runtime.InteropServices;
namespace BridgeLabTest {
    public static class NativeThread {
        [DllImport("kernel32.dll", SetLastError=true)]
        public static extern IntPtr OpenThread(uint access, bool inherit, uint id);
        [DllImport("kernel32.dll", SetLastError=true)]
        public static extern uint SuspendThread(IntPtr handle);
        [DllImport("kernel32.dll", SetLastError=true)]
        public static extern bool CloseHandle(IntPtr handle);
    }
}
"@
        }
        Assert ((Submit 'api/session/bridge-loopback' '{}').StatusCode -eq 200) 'Failed to start the stall test.'
        $null = Wait-Stage 'loopback-ready'
        $pidClause = "Name='KunpengBridge.Preview.exe' AND ParentProcessId=$($p.Id)"
        $matches = @(Get-CimInstance Win32_Process -Filter $pidClause | Where-Object { $_.ExecutablePath -eq $tool })
        Assert ($matches.Count -eq 1) 'Could not verify the owned candidate worker to suspend.'
        $nt = Get-Process -Id $matches[0].ProcessId
        try {
            $count = 0
            foreach ($thread in $nt.Threads) {
                $handle = [BridgeLabTest.NativeThread]::OpenThread(2,$false,$thread.Id)
                if ($handle -eq [IntPtr]::Zero) { continue }
                try {
                    if ([BridgeLabTest.NativeThread]::SuspendThread($handle) -ne [uint32]::MaxValue) { $count++ }
                } finally { $null = [BridgeLabTest.NativeThread]::CloseHandle($handle) }
            }
            Assert ($count -gt 0) 'Test could not suspend owned worker threads.'
            $end = (Get-Date).AddSeconds(8)
            do {
                Start-Sleep -Milliseconds 100
                $stalled = Get-LocalJson 'api/session'
            } until ($stalled.state -eq 'error' -or (Get-Date) -gt $end)
            # Keep this script ASCII-only so Windows PowerShell 5.1 and 7 parse it identically.
            Assert (!$stalled.running -and $stalled.dualSenseStage -eq 'loopback-failed' -and $stalled.message -match '\u5fc3\u8df3\u4e2d\u65ad') 'Web did not fail closed after the owned worker stalled.'
            Assert ($nt.WaitForExit(3000)) 'The timed-out worker was not reaped.'
        } finally { Stop-Owned $nt }
        Assert ((Submit 'api/session/bridge-loopback' '{}').StatusCode -eq 200) 'Cannot restart after the watchdog stopped the worker.'
        Remove-Loopback (Wait-Stage 'loopback-ready')
        Write-Host 'PASS: owned worker stalled, reverse watchdog reported failure and allowed a clean restart'
    }
} finally {
    if (!$p.HasExited) {
        try {
            $s = Get-LocalJson 'api/session'
            if ($s.running -or ($s.state -eq 'starting' -and $s.sessionId)) { Remove-Loopback $s }
        } catch { Write-Warning $_ }
    }
    Stop-Owned $p
}
Write-Host 'PASS: default off; page and real Web/worker start/ack/stop/restart; origin, marker and stale-session guards'

function New-Worker($hostHandle, [int]$leaseDelta) {
    $name = 'Local\BTHaptics.DsLoopback.v1.' + [Guid]::NewGuid().ToString('N')
    $map = [IO.MemoryMappedFiles.MemoryMappedFile]::CreateNew($name, 32)
    $view = $map.CreateViewAccessor()
    $view.Write([long]24,[int]([Environment]::TickCount - $leaseDelta))
    $info = [Diagnostics.ProcessStartInfo]::new($tool)
    $info.CreateNoWindow = $true
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $engine = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../engine/target/release/bt-haptics-engine.exe')).ProviderPath
    # Quotes cannot appear in a Windows filename; the DLL path never ends in a slash.
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $info.Arguments = '--web-loopback-v1 "{0}" {1} {2} "{3}" "{4}"' -f $name, $hostHandle.Id.ToString($culture), $hostHandle.StartTime.ToFileTimeUtc().ToString($culture), $dll, $engine
    $child = [Diagnostics.Process]::Start($info)
    @{Child=$child; Map=$map; View=$view; Out=$child.StandardOutput.ReadLineAsync(); Err=$child.StandardError.ReadToEndAsync()}
}
function Dispose-Worker($test) {
    if (!$test) { return }
    try { Stop-Owned $test.Child }
    finally { $test.View.Dispose(); $test.Map.Dispose() }
}
$hostProcess = Get-Process -Id $PID
$test = New-Worker $hostProcess 0
try {
    Assert ($test.Out.Wait(3000) -and $test.Out.Result -eq 'BTH_LOOPBACK_READY v1') 'Lease test did not reach ready.'
    Assert ($test.Child.WaitForExit(6000) -and $test.Child.ExitCode -ne 0) 'Stalled parent lease did not fail closed.'
    Assert ($test.Err.Result.Contains('BTH_LOOPBACK_LEASE_EXPIRED')) 'Missing lease-expiry reason.'
} finally { Dispose-Worker $test }
$helper = Start-Process -FilePath (Get-Process -Id $PID).Path -ArgumentList '-NoProfile','-Command','"Start-Sleep -Seconds 60"' -WindowStyle Hidden -PassThru
$test = $null
try {
    $test = New-Worker $helper 0
    Assert ($test.Out.Wait(3000) -and $test.Out.Result -eq 'BTH_LOOPBACK_READY v1') 'Parent-loss test did not reach ready.'
    $helper.Kill()
    Assert ($helper.WaitForExit(2000)) 'Owned helper did not exit.'
    Assert ($test.Child.WaitForExit(6000) -and $test.Child.ExitCode -ne 0) 'Worker did not exit after host termination.'
    Assert ($test.Err.Result.Contains('BTH_LOOPBACK_PARENT_LOST')) 'Missing parent-loss reason.'
} finally { Dispose-Worker $test; Stop-Owned $helper }
Write-Host 'PASS: expired heartbeat and parent exit close unattached virtual device and report distinct reasons'
