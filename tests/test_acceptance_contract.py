# SPDX-License-Identifier: GPL-3.0-only
"""The negative tests must fail closed without a device, external network or executable."""
import contextlib
import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import acceptance_contract as gate
import verify_local_launcher as launch


class ContractTest(unittest.TestCase):
    def test_flattening_empty_suite_is_not_success(self):
        gate.validate_contract(gate.CONTRACT)
        with self.assertRaises(ValueError):
            gate.validate_contract({**gate.CONTRACT, "contracts": []})
        for suite in gate.SUITES:
            with self.assertRaisesRegex(ValueError, "missing/ignored"):
                gate.verify(suite, set())

    def test_skips_filtered_out_todos_and_passing_file_suites_are_not_case_passes(self):
        tap = "ok 1 - individual case\nok 2 - skipped # SKIP\nok 3 - planned # TODO\nok 4 - file.test.mjs\n"
        self.assertEqual(gate.parse_passes("web", tap), {"individual case", "file.test.mjs"})
        cargo = "test path::actual ... ok\ntest path::ignored ... ignored, needs hardware\n"
        self.assertEqual(gate.parse_passes("engine", cargo), {"path::actual"})
        cases = ("test_actual (__main__.ContractTest.test_actual) ... ok\n"
                 "test_missing (__main__.ContractTest.test_missing) ... skipped 'Windows only'\n"
                 "test_alias (__main__.ContractTest.test_actual) ... ok\n")
        self.assertEqual(gate.parse_passes("packaging", cases), {"__main__.ContractTest.test_actual"})

    def test_case_stream_is_separate_from_concurrent_diagnostics(self):
        with contextlib.redirect_stdout(io.StringIO()):
            out = gate.run([sys.executable, "-c",
                            "import sys; print('test path::forged ... ok', file=sys.stderr); print('test path::actual ... ok')"])
        self.assertEqual(gate.parse_passes("engine", out), {"path::actual"})

    def test_another_module_cannot_impersonate_a_missing_assertion(self):
        fixture = {"contracts": [{"id": "fixture", "mustPass": {"padlink": ["feedback::cleanup"]}}]}
        actual = gate.parse_passes("padlink", "test unrelated::cleanup ... ok\ntest feedback::cleanup ... ignored\n")
        with patch.object(gate, "CONTRACT", fixture), self.assertRaisesRegex(ValueError, "feedback::cleanup"):
            gate.verify("padlink", actual)

    def test_ordinary_and_daily_share_size_budget_only_separate_lab_is_exempt(self):
        with tempfile.TemporaryDirectory() as tmp:
            p, daily, lab = (Path(tmp) / name for name in ("fixture.bin", "daily.bin", "lab.bin"))
            p.write_bytes(b"x" * 8)
            daily.write_bytes(gate.DAILY_MARKER)
            lab.write_bytes(gate.RECEIVER_VALIDATION_MARKER)
            with patch.dict(gate.CONTRACT, fullPlayerMaxBytes=7):
                with self.assertRaisesRegex(ValueError, "budget"):
                    gate.image_policy(p)
                with self.assertRaisesRegex(ValueError, "budget"):
                    gate.candidate_image_policy(p, daily, "daily")
                gate.candidate_image_policy(p, lab, "lab")
                with self.assertRaisesRegex(ValueError, "variant"):
                    gate.candidate_image_policy(p, daily, "lab")
                p.write_bytes(b"x" * 7)
                gate.image_policy(p)
                gate.candidate_image_policy(p, daily, "daily")
                with self.assertRaisesRegex(ValueError, "variant"):
                    gate.candidate_image_policy(p, lab, "daily")

    def test_packaged_browser_evidence_is_bound_to_file_and_complete(self):
        with tempfile.TemporaryDirectory() as tmp:
            p, r = Path(tmp) / "player", Path(tmp) / "report"
            p.write_bytes(b"fixture")
            cases = sorted({t for c in gate.CONTRACT["contracts"] for t in c["mustPass"].get("browser", [])})
            report = {"exe_sha256": hashlib.sha256(p.read_bytes()).hexdigest(), "summary": "PASS", "issues": [],
                      "variant":"ordinary","isolated_no_device":True,
                      "checks": [{"name": n, "pass": True} for n in cases]}
            r.write_text(json.dumps(report))
            with contextlib.redirect_stdout(io.StringIO()):
                gate.verify_browser(r, p)
            p.write_bytes(b"other")
            with self.assertRaisesRegex(ValueError, "different launcher"):
                gate.verify_browser(r, p)
            p.write_bytes(b"fixture")
            report["checks"].pop()
            r.write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, "missing/ignored"):
                gate.verify_browser(r, p)

    def test_production_probe_gate_demands_explicit_rejection_not_just_exit_failure(self):
        import subprocess
        exe = Path(__file__)
        pulse = [str(exe.resolve()), "--flydigi-receiver-grip-probe-v1", "--software-self-test"]
        continuous = [str(exe.resolve()), "--flydigi-receiver-grip-v1", "--software-self-test"]
        host = [str(exe.resolve()), gate.HOST_FIXTURE_CMD]
        diagnostic = [str(exe.resolve()), gate.PROCESS_DIAGNOSTIC_CMD]
        daily = [str(exe.resolve()), gate.DAILY_CMD]
        for code, err in ((0, "wireless grip validation is disabled in production"), (1, "invalid path"),
                          (1, "configuration error")):
            with patch.object(gate.subprocess, "run", return_value=subprocess.CompletedProcess(pulse, code, "", err)) as run:
                with self.assertRaisesRegex(ValueError, "release engine did not explicitly reject"):
                    gate.production_engine(exe)
                self.assertEqual(run.call_args.args[0], pulse)
        pulse_refusal = subprocess.CompletedProcess(pulse, 1, "", "Wireless grip validation is disabled in production")
        continuous_refusal = subprocess.CompletedProcess(continuous, 1, "", "Wireless continuous validation is disabled in production")
        # Correct old-entry behavior is not permission to miss the new continuous entry.
        with patch.object(gate.subprocess, "run", side_effect=[pulse_refusal, subprocess.CompletedProcess(
                continuous, 0, "", "Wireless continuous validation is disabled in production")]):
            with self.assertRaisesRegex(ValueError, "--flydigi-receiver-grip-v1"):
                gate.production_engine(exe)
        host_refusal = subprocess.CompletedProcess(host, 1, "", "Wireless host IPC software fixture is disabled in production")
        with patch.object(gate.subprocess, "run", side_effect=[pulse_refusal, continuous_refusal,
                          subprocess.CompletedProcess(host, 1, "", "invalid arguments")]):
            with self.assertRaisesRegex(ValueError, gate.HOST_FIXTURE_CMD):
                gate.production_engine(exe)
        diag_refusal = subprocess.CompletedProcess(diagnostic, 1, "", "Flydigi process capture diagnostic is disabled in production")
        with patch.object(gate.subprocess, "run", side_effect=[pulse_refusal, continuous_refusal, host_refusal,
                          subprocess.CompletedProcess(diagnostic, 1, "", "invalid arguments")]):
            with self.assertRaisesRegex(ValueError, gate.PROCESS_DIAGNOSTIC_CMD):
                gate.production_engine(exe)
        daily_refusal = subprocess.CompletedProcess(daily, 1, "", gate.DAILY_REFUSAL)
        with patch.object(gate.subprocess, "run", side_effect=[pulse_refusal, continuous_refusal, host_refusal, diag_refusal,
                          subprocess.CompletedProcess(daily, 1, "", "Usage:")]):
            with self.assertRaisesRegex(ValueError, gate.DAILY_CMD):
                gate.production_engine(exe)
        with patch.object(gate.subprocess, "run", side_effect=[pulse_refusal, continuous_refusal, host_refusal,
                          diag_refusal, daily_refusal]) as run:
            gate.production_engine(exe)
            self.assertEqual([call.args[0] for call in run.call_args_list], [pulse, continuous, host, diagnostic, daily])
        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / "daily.exe"
            exe.write_bytes(gate.DAILY_MARKER)
            with patch.object(gate.subprocess, "run", side_effect=[pulse_refusal, continuous_refusal, host_refusal, diag_refusal,
                              subprocess.CompletedProcess([], 1, "", "Usage: " + gate.DAILY_CMD)]):
                gate.daily_engine(exe)
            with self.assertRaisesRegex(ValueError, "ordinary engine advertises"):
                gate.production_engine(exe)
            exe.write_bytes(gate.DAILY_MARKER + gate.RECEIVER_VALIDATION_MARKER)
            with self.assertRaisesRegex(ValueError, "exclusive runtime marker"):
                gate.daily_engine(exe)
            with self.assertRaisesRegex(ValueError, "advertises daily output"):
                gate.lab_engine(exe)

    def test_lab_runtime_must_explicitly_report_software_only(self):
        import subprocess
        exe = Path(__file__)
        pulse = subprocess.CompletedProcess([], 0, "receiver_lab_selftest=passed hardware=false\n", "")
        invalid = subprocess.CompletedProcess([], 0, "receiver_continuous_selftest=passed hardware=true\n", "")
        dynamic = "receiver_dynamic_process_pcm_selftest=passed hardware=false fresh_batches=1051 processed_frames=463491 nonzero_changes=207 distinct=79 span_ms=10460 max_gap_ms=80\n"
        zero = "receiver_zero_position_process_pcm_selftest=passed hardware=false fresh_batches=2997 processed_frames=1321677 nonzero_changes=592 distinct=89 span_ms=29960 max_gap_ms=80\n"
        silence = "receiver_zero_position_silence_process_pcm_selftest=passed hardware=false fresh_batches=2997 processed_frames=1321677 nonzero_changes=553 distinct=83 span_ms=29960 max_gap_ms=80\n"
        quiet = "receiver_zero_position_silence_evidence hardware=false quiet_batches=200 late_changes=175 quiet_zero=1 final_zero=1\n"
        daily = "receiver_daily_virtual_fifteen_minute_selftest=passed hardware=false nonzero_writes=12750 max_level=26 hard_deadline_secs=900 terminal_zero=1\n"
        refusal = subprocess.CompletedProcess([], 1, "", gate.DAILY_REFUSAL)
        terminal = "receiver_terminal_stop_race_selftest=passed hardware=false zero_priority=true fault_preserved=true\n"
        good = subprocess.CompletedProcess([], 0, dynamic + zero + silence + quiet + daily + terminal + "receiver_continuous_selftest=passed hardware=false\n", "")
        no_consent = subprocess.CompletedProcess([], 1, "", "Usage:")
        no_identity = subprocess.CompletedProcess([], 1, "", "FLYDIGI_PROCESS_CAPTURE_IDENTITY")
        with patch.object(gate, "RECEIVER_VALIDATION_MARKER", b"def test_lab_runtime"):
            with patch.object(gate.subprocess, "run", side_effect=[refusal, pulse, invalid]):
                with self.assertRaisesRegex(ValueError, "software-only runtime did not pass"):
                    gate.lab_engine(exe)
            with patch.object(gate.subprocess, "run", side_effect=[refusal, pulse, good, no_consent, no_identity]) as run:
                gate.lab_engine(exe)
                self.assertEqual([c.args[0][1:] for c in run.call_args_list],
                                 [[gate.DAILY_CMD], ["--flydigi-receiver-grip-probe-v1", "--software-self-test"],
                                  ["--flydigi-receiver-grip-v1", "--software-self-test"],
                                  [gate.PROCESS_DIAGNOSTIC_CMD],
                                  [gate.PROCESS_DIAGNOSTIC_CMD, "invalid", "--confirm-process-metadata-only"]])
            with patch.object(gate.subprocess, "run", side_effect=[refusal, pulse, good, no_consent,
                              subprocess.CompletedProcess([], 0, "", "")]):
                with self.assertRaisesRegex(ValueError, "did not reject"):
                    gate.lab_engine(exe)
            for wrong in (daily.replace("max_level=26", "max_level=64"), daily.replace("terminal_zero=1", "terminal_zero=0"),
                          daily.replace("hard_deadline_secs=900", "hard_deadline_secs=1800"), daily.replace("nonzero_writes=12750", "nonzero_writes=1")):
                invalid_daily = subprocess.CompletedProcess([], 0, good.stdout.replace(daily, wrong), "")
                with patch.object(gate.subprocess, "run", side_effect=[refusal, pulse, invalid_daily]):
                    with self.assertRaisesRegex(ValueError, "daily model lacks"):
                        gate.lab_engine(exe)
            for wrong in ("", terminal.replace("zero_priority=true", "zero_priority=false"),
                          terminal.replace("fault_preserved=true", "fault_preserved=false"),
                          terminal.replace("hardware=false", "hardware=true"), terminal + terminal):
                invalid_terminal = subprocess.CompletedProcess([], 0, good.stdout.replace(terminal, wrong), "")
                with patch.object(gate.subprocess, "run", side_effect=[refusal, pulse, invalid_terminal]):
                    with self.assertRaisesRegex(ValueError, "stop race lacks"):
                        gate.lab_engine(exe)
        baseline = dynamic + zero + silence + quiet
        gate.verify_dynamic_evidence(baseline)
        for wrong in (dynamic, zero, dynamic + zero, baseline.replace(zero, zero.replace("hardware=false", "hardware=true")),
                      baseline.replace(zero, zero.replace("span_ms=29960", "span_ms=1000")),
                      baseline.replace(zero, zero.replace("max_gap_ms=80", "max_gap_ms=900")),
                      baseline.replace(zero, zero.replace("nonzero_changes=592", "nonzero_changes=0")),
                      baseline.replace(quiet, ""), baseline.replace("quiet_batches=200", "quiet_batches=0"),
                      baseline.replace("late_changes=175", "late_changes=1"),
                      baseline.replace("quiet_zero=1", "quiet_zero=0"), baseline.replace("final_zero=1", "final_zero=0")):
            with self.assertRaisesRegex(ValueError, "software scenarios|starved|quiet-window"):
                gate.verify_dynamic_evidence(wrong)
        with patch.object(gate, "RECEIVER_VALIDATION_MARKER", b"def test_lab_runtime"):
            with self.assertRaisesRegex(ValueError, "ordinary engine advertises"):
                gate.production_engine(exe)

    def test_real_host_fixture_requires_exact_executed_case_and_distinct_engine_evidence(self):
        ok = f"test {gate.HOST_FIXTURE_TEST} ... ok\n"
        normal = "FLYDIGI_RECEIVER_HOST_IPC_TEST mode=normal hardware=false synthetic_nonzero=8 synthetic_zero=1 lease_revoked=no terminal_zero=1 same_owner=true\n"
        failure = "FLYDIGI_RECEIVER_HOST_IPC_TEST mode=failure hardware=false synthetic_nonzero=8 synthetic_zero=1 lease_revoked=yes terminal_zero=1 same_owner=true\n"
        with contextlib.redirect_stdout(io.StringIO()):
            gate.verify_host_evidence(ok + normal + failure)
            gate.verify_host_evidence(ok + normal.replace("synthetic_zero=1","synthetic_zero=2") + failure)
            for wrong in (ok + normal, ok + normal + normal, ok + normal + failure.replace("yes", "no"),
                          ok + normal + failure.replace("hardware=false", "hardware=true"),
                          ok + normal + failure.replace("synthetic_zero=1", "synthetic_zero=0"),
                          ok + normal + failure.replace("synthetic_zero=1", "synthetic_zero=9"),
                          ok + normal + failure.replace("terminal_zero=1", "terminal_zero=0"),
                          ok + normal + failure.replace("same_owner=true", "same_owner=false")):
                with self.assertRaisesRegex(ValueError, "terminal revocation evidence"):
                    gate.verify_host_evidence(wrong)
            with self.assertRaisesRegex(ValueError, "missing/ignored"):
                gate.verify_host_evidence(ok.replace("... ok", "... ignored") + normal + failure)
            daily_ok = f"test {gate.DAILY_HOST_TEST} ... ok\n"
            daily_reports = normal.replace("mode=normal", "mode=daily-normal") + failure.replace("mode=failure", "mode=daily-failure")
            gate.verify_host_evidence(daily_ok + daily_reports, True)
            with self.assertRaisesRegex(ValueError, "terminal revocation"):
                gate.verify_host_evidence(daily_ok + normal + failure, True)

    @unittest.skipUnless(os.name == "nt", "Windows packaging producer and verifier")
    def test_padlink_manifest_is_actual_source_build_and_rejects_foreign_or_changed_bytes(self):
        # Exercise the PowerShell producer/consumer, never execute the inert
        # fixture. The final candidate CI independently rebuilds and inspects
        # the actual PE even when an unrelated EXE exists beside the DLL.
        shell = shutil.which("pwsh") or shutil.which("powershell")
        self.assertIsNotNone(shell)
        with tempfile.TemporaryDirectory(prefix="padlink-provenance-") as tmp:
            root = Path(tmp)
            binary = root / "padlink/target/release/padlink.exe"
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"source-built inert fixture, never executable")
            script = """$ErrorActionPreference='Stop'
. $env:BTH_PADLINK_HELPER
$ProjectRoot=$env:BTH_PADLINK_FIXTURE
function Build-RustProgram([string]$Project,[string]$Target,[string[]]$Extra=@(),[string]$TargetDir) {
    if ($Project -cne 'padlink' -or $Extra.Count) { throw 'Unexpected fixture build options.' }
    New-Item -ItemType Directory -Path $Target -Force | Out-Null
}
# Real no-Git source state; the archive producer does not claim any HEAD.
$archive=Join-Path $ProjectRoot 'archive'
Build-PadLink $archive
$state=Get-BuildSourceState
$archiveInfo=Confirm-PadLinkBuild $archive $state
if ($null -ne $archiveInfo.commit -or $null -ne $archiveInfo.dirty) { throw 'Archive claims Git identity.' }
# Mock only the source snapshot and compilation. The real copy, digest,
# manifest writer and verifier remain unchanged.
$script:sourceFixture=@{Commit=('a'*40);Dirty=$false}
function Get-BuildSourceState { return $script:sourceFixture }
$dest=Join-Path $ProjectRoot 'fresh'
Build-PadLink $dest
$built=Confirm-PadLinkBuild $dest $sourceFixture
if ($built.commit -cne $sourceFixture.Commit -or $built.feature -cne 'default' -or
    $built.sha256 -ne (Get-FileHash -LiteralPath (Join-Path $ProjectRoot 'padlink/target/release/padlink.exe')).Hash) {
    throw 'Rebuilt source proof mismatch.'
}
$manifest=Join-Path $dest 'padlink-build-info.json'
$exe=Join-Path $dest 'KunpengBridge.Preview.exe'
$good=Get-Content -LiteralPath $manifest -Raw
function Reject([string]$case,[string]$expected) {
    $failure=$null
    try { $null=Confirm-PadLinkBuild $dest $sourceFixture }
    catch { $failure=$_.Exception.Message }
    if (!$failure -or !$failure.Contains($expected)) { throw "Unexpected acceptance/error for $case : $failure" }
    Write-Output "REJECT $case"
}
$invalid=[ordered]@{commit=('b'*40);dirty=$true;version='0.0.1';feature='foreign';executable='../old.exe';sha256=('0'*64);bytes=1;component='other'}
foreach ($entry in $invalid.GetEnumerator()) {
    $bad=$good|ConvertFrom-Json
    $bad.($entry.Key)=$entry.Value
    $bad|ConvertTo-Json|Set-Content -LiteralPath $manifest -Encoding utf8
    Reject $entry.Key 'manifest does not match'
}
$bad=$good|ConvertFrom-Json
$bad.PSObject.Properties.Remove('dirty')
$bad|ConvertTo-Json|Set-Content -LiteralPath $manifest -Encoding utf8
Reject 'incomplete' 'Incomplete PadLink'
Set-Content -LiteralPath $manifest -Value $good -Encoding utf8
[IO.File]::WriteAllBytes($exe,[Text.Encoding]::UTF8.GetBytes('foreign inert bytes'))
Reject 'foreign-bytes' 'manifest does not match'
Remove-Item -LiteralPath $manifest
Reject 'missing' 'Missing PadLink'
"""
            result = subprocess.run(
                [shell, "-NoProfile", "-NonInteractive", "-Command", script],
                env={**os.environ, "BTH_PADLINK_HELPER": str(gate.ROOT / "tools/cargo.ps1"),
                     "BTH_PADLINK_FIXTURE": str(root)},
                capture_output=True, encoding="utf-8", errors="replace", timeout=45)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            for case in ("commit", "dirty", "version", "feature", "executable", "sha256",
                         "bytes", "component", "incomplete", "foreign-bytes", "missing"):
                self.assertIn(f"REJECT {case}", result.stdout)

    def test_ordinary_http_gate_sends_no_target_and_rejects_exposed_route(self):
        from urllib.error import HTTPError
        class Response(io.BytesIO):
            status = 200
        class Local:
            def __init__(self, exposed=None):
                self.paths = []
                self.exposed = exposed
            def open(self, req, timeout):
                self.paths.append(req.full_url)
                assert req.full_url.startswith("http://127.0.0.1:9876/api/")
                if req.get_method() == "GET":
                    assert req.full_url.endswith("/session")
                    return Response(b'{"state":"stopped"}')
                assert req.get_method() == "POST" and req.data == b"{}"
                if req.full_url.endswith(self.exposed or "/unreachable"):
                    return Response(b'{}')
                raise HTTPError(req.full_url, 404, "synthetic", {}, None)
        good = Local()
        launch.verify_production_routes(good, "http://127.0.0.1:9876", "synthetic")
        self.assertEqual([s.rsplit("/", 1)[-1] for s in good.paths],
                         ["session", "prepare", "start", "cancel", "session"])
        with self.assertRaisesRegex(RuntimeError, "exposes wireless validation start"):
            launch.verify_production_routes(Local("/start"), "http://127.0.0.1:9876", "synthetic")

    def test_readonly_low_label_blocks_without_any_attempt_to_repair(self):
        with patch.object(launch, "integrity", return_value=4096), self.assertRaisesRegex(ValueError, "os error 5"):
            launch.check_label(Path("fixture"))


if __name__ == "__main__":
    # Keep only the actual passed unittest lines on stdout. The source gate
    # checks the exact packaging regression name, not a skipped test or count.
    unittest.main(testRunner=unittest.TextTestRunner(stream=sys.stdout, verbosity=2, buffer=True))
