# SPDX-License-Identifier: GPL-3.0-only
param(
    [Parameter(Mandatory)][string]$Preview,
    [Parameter(Mandatory)][string]$Engine
)
$ErrorActionPreference = 'Stop'
$preview = (Resolve-Path -LiteralPath $Preview).ProviderPath
$engine = (Resolve-Path -LiteralPath $Engine).ProviderPath
if ($preview -notmatch 'KunpengBridge\.Preview\.exe$') { throw 'Expected KunpengBridge.Preview.exe for -Preview.' }

# Windows PowerShell 5.1 turns redirected native stderr into terminating
# records when ErrorActionPreference is Stop. Capture both commands first.
$previousErrorAction = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
try {
    $text = (& $preview --test-output $engine 2>&1 | Out-String)
    $testCode = $LASTEXITCODE
    $bench = (& $preview --bench-feedback $engine 2>&1 | Out-String)
    $benchCode = $LASTEXITCODE
} finally { $ErrorActionPreference = $previousErrorAction }
if ($testCode -ne 0) { throw "--test-output failed with exit code $testCode.`n$text" }
if ($text -notmatch [regex]::Escape('PASS: native IPC dry run, channel order, close and expiry, stalled worker acknowledgement')) {
    throw "--test-output did not report the expected acknowledgement PASS.`n$text"
}

if ($benchCode -ne 0) { throw "--bench-feedback failed with exit code $benchCode.`n$bench" }
$pattern = 'BRIDGE_BENCH mode=feedback-dry-run frames=(\d+) elapsed_ms=(\d+) target_period_us=4000 ack_roundtrip_n=(\d+) ack_roundtrip_p50_us=(\d+) ack_roundtrip_p95_us=(\d+) ack_roundtrip_p99_us=(\d+) ack_roundtrip_max_us=(\d+) send_period_n=(\d+) send_period_p50_us=(\d+) send_period_p95_us=(\d+) send_period_p99_us=(\d+) send_period_max_us=(\d+)'
$m = [regex]::Match($bench, $pattern)
if (!$m.Success) { throw "--bench-feedback did not emit the complete request-ack report.`n$bench" }
$frames = [int]$m.Groups[1].Value
if ($frames -le 0 -or [int]$m.Groups[3].Value -ne $frames) { throw 'Benchmark frame and request-ack counts disagree.' }
if ([int]$m.Groups[8].Value -ne ($frames - 1)) { throw 'Benchmark send-period count is not frames-1.' }
foreach ($base in @(4, 9)) {
    $p50 = [int]$m.Groups[$base].Value; $p95 = [int]$m.Groups[$base + 1].Value
    $p99 = [int]$m.Groups[$base + 2].Value; $max = [int]$m.Groups[$base + 3].Value
    if ($p50 -gt $p95 -or $p95 -gt $p99 -or $p99 -gt $max) { throw 'Benchmark percentiles are not monotonic.' }
}
Write-Host ("PASS: bridge feedback request ack, timeout/kill path, and benchmark ({0} frames, {1} ms)" -f $frames, $m.Groups[2].Value)
