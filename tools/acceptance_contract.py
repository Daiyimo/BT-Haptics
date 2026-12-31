# SPDX-License-Identifier: GPL-3.0-only
"""Run the real regression suites once. Absence/SKIP of a release contract is failure."""
import argparse
import hashlib
import json
import os
import re
import subprocess
import struct
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CONTRACT = json.loads((ROOT / "tests/acceptance-contract.json").read_text("utf-8"))
SUITES = {"desktop", "engine", "padlink", "engineReceiverLab", "desktopReceiverLab", "receiverHostIntegration",
          "engineReceiverRuntime", "desktopReceiverProcess", "receiverDailyHostIntegration", "web", "browser",
          "browserReceiverProcess", "browserReceiverLab", "packaging",
          "dsDriverlessOrdinary", "dsDriverlessDaily", "dsDriverlessLab",
          "nonrawOrdinary", "nonrawDaily", "nonrawReceiverLab"}
OEM_HASH = "923464e07dabe43a2feb8b2606337b5a5968b4562b69f3a2730066e6fcf4f320"
OEM_LENGTH = 146667
RECEIVER_VALIDATION_MARKER = b'FLYDIGI_RECEIVER_VALIDATION_READY'
HOST_FIXTURE_CMD = '--self-test-wireless-host-monitor-v1'
HOST_FIXTURE_TEST = 'session::tests::receiver_validation_host_monitor_real_engine_fixture'
PROCESS_DIAGNOSTIC_CMD = '--flydigi-process-capture-diagnostic-v1'
DAILY_CMD = '--flydigi-receiver-process-grip-v1'
DAILY_MARKER = b'FLYDIGI_RECEIVER_PROCESS_RUNTIME_BUILD_V1'
DAILY_REFUSAL = 'wireless daily process output is disabled in this build'
RAW_CMD_MARKER = b"--flydigi-raw-observation-probe-v1"
RAW_DISABLED_MARKER = b"Real raw observation probe is disabled in this build"
RAW_ONLY_MARKERS = (
    b"--confirm-raw-observation",
    b"FLYDIGI_RAW_READY duration_ms=6000",
    b"FLYDIGI_RAW_OBSERVATION_PROBE_V1",
    b"set_write_submitted=", b"set_write_uncertain=",
    b"restore_write_attempted=", b"restore_write_submitted=", b"restore_write_uncertain=",
    b"final_state_verified=",
    b"basic_buttons_single_seen=", b"axis_direction_frames_neg_center_pos=",
)
NONRAW_SUITES = {"ordinary": "nonrawOrdinary", "daily": "nonrawDaily", "lab": "nonrawReceiverLab"}
NONRAW_ANCHOR = "exclusive raw CLI disabled; no raw READY/observation/confirmation/report markers; PE x64"
DAILY_HOST_TEST = 'session::tests::receiver_daily_host_monitor_real_engine_fixture'
VIIPER_DRIVERLESS_SHA = "6bbb42ad59d633ec48744dbf373dcbfab323c9a338921bc0ca3d6c92332fb8b3"
DS_DRIVERLESS_MARKER = ("FLYDIGI_DS_INTEGRATED_PREVIEW input_owner=true rear_zero=true stereo=true "
                        "complex_force_rejected=true lightbar_rgb_black_release=true stale_feedback_revoked=true "
                        "fresh_recovery=true terminal_no_rearm=true hardware_output=false")
DS_NEUTRAL_BARRIER_ANCHOR = "FLYDIGI_DS_NEUTRAL_BARRIER require_ack_before_arm=true hardware_output=false disarmed_confirmations>=3"
DS_DRIVERLESS_CLEANUP = "PASS: Flydigi mock-only DS software loopback (attach=false, no HID/XInput/device)"
DS_DRIVERLESS_SUITES = {"ordinary": "dsDriverlessOrdinary", "daily": "dsDriverlessDaily", "lab": "dsDriverlessLab"}



def require(condition, message):
    if not condition:
        raise ValueError(message)


def validate_contract(spec):
    rows = spec["contracts"]
    require(spec.get("schema") == 1 and rows and spec.get("manual"), "incomplete acceptance contract")
    require(isinstance(spec.get("fullPlayerMaxBytes"), int) and spec["fullPlayerMaxBytes"] > 0,
            "missing full launcher size budget")
    require(len({r["id"] for r in rows}) == len(rows), "duplicate contract ID")
    for r in rows:
        cases = r["mustPass"]
        require(r["id"] and r["requirement"] and cases and set(cases) <= SUITES, f"invalid {r}")
        require(all(isinstance(v, list) and v and all(isinstance(n, str) and n for n in v)
                    for v in cases.values()), f"missing test anchors: {r['id']}")
    require(set().union(*(r["mustPass"] for r in rows)) == SUITES, "missing suite anchors")


def verify(suite, actual):
    missing = [f"{row['id']}: {name}" for row in CONTRACT["contracts"]
               for name in row["mustPass"].get(suite, []) if name not in actual]
    require(not missing, f"{suite}: missing/ignored/renamed contract tests: {missing}")
    n = sum(len(row["mustPass"].get(suite, [])) for row in CONTRACT["contracts"])
    print(f"PASS {suite} acceptance anchors ({n} required; {len(actual)} distinct passing checks)")


def parse_passes(suite, output):
    if suite == "web":
        return {m[1] for m in re.finditer(r"^ok \d+ - (.+?)\s*$", output, re.M)
                if not re.search(r"\s#\s*(SKIP|TODO)\b", m[1], re.I)}
    if suite == "packaging":
        return {m[2] for m in re.finditer(r"^(test_\w+) \((__main__\.ContractTest\.\1)\) \.\.\. ok\s*$", output, re.M)}
    return {m[1] for m in re.finditer(r"^test (\S+) \.\.\. ok\s*$", output, re.M)}


def run(command, env=None, timeout=None, preserve_stdout_line_endings=False):
    print("+", subprocess.list2cmdline(list(map(str, command))), flush=True)
    # Keep libtest/TAP case output on stdout separate from concurrent
    # native diagnostic stderr (which can split a real test line if merged).
    # Neither a log on stderr nor a fragmented line may impersonate a pass.
    p = subprocess.run(command, cwd=ROOT, env={**os.environ, "CARGO_TERM_COLOR": "never",
                       "NO_COLOR": "1", "PYTHONUTF8": "1", **(env or {})}, stdout=subprocess.PIPE,
                       stderr=subprocess.PIPE,
                       encoding=None if preserve_stdout_line_endings else "utf-8",
                       errors=None if preserve_stdout_line_endings else "replace", timeout=timeout)
    stdout, stderr = p.stdout, p.stderr
    if preserve_stdout_line_endings:
        # subprocess text mode would silently convert bare CR into LF,
        # unlike the Desktop's raw UTF-8 stdout parsing.
        stdout, stderr = stdout.decode("utf-8", "replace"), stderr.decode("utf-8", "replace")
    if stderr:
        print(stderr, flush=True)
    print(stdout, flush=True)
    p.check_returncode()
    return stdout


def source():
    output = run([sys.executable, "-X", "utf8", "-B", "tests/test_acceptance_contract.py"])
    verify("packaging", parse_passes("packaging", output))
    # Unit tests use isolated disposable fixtures. Do not use this staging directory
    # for the ordinary-profile launcher gate, which must exercise the real final path.
    work = ROOT / "artifacts"
    work.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="contract-fixtures-", dir=work) as tmp:
        rust_suites({"TEMP": tmp, "TMP": tmp, "TMPDIR": tmp})
    tests = sorted((ROOT / "tests/web").glob("*.test.mjs"))
    require(tests, "missing frontend tests")
    output = run(["node", "--test", "--test-reporter=tap", *tests])
    verify("web", parse_passes("web", output))


def rust_suites(env):
    for suite in ("engine", "desktop", "padlink"):
        output = run(["cargo", "test", "--locked", "--manifest-path", f"{suite}/Cargo.toml"], env)
        verify(suite, parse_passes(suite, output))
    # Default tests alone do not prove the full player's gates. Both other
    # non-wireless-lab build flavors must retain the same desktop contract.
    for feature in ("full", "lab"):
        output = run(["cargo", "test", "--locked", "--manifest-path", "desktop/Cargo.toml",
                      "--features", feature], env)
        verify("desktop", parse_passes("desktop", output))
    # Explicit distinct validation feature; false/absent authorization and
    # typed transport checks belong to software-only tests in this build.
    output = run(["cargo", "test", "--locked", "--manifest-path", "desktop/Cargo.toml",
                  "--features", "full,wireless-receiver-lab"], env)
    verify("desktopReceiverLab", parse_passes("desktopReceiverLab", output))
    verify("desktop", parse_passes("desktop", output))
    # Actual daily candidate shares the safety tests but cannot run a lab
    # physical CLI. Keep the separately compiled feature in source coverage.
    output = run(["cargo", "test", "--locked", "--manifest-path", "desktop/Cargo.toml",
                  "--features", "full,wireless-receiver-process"], env)
    verify("desktopReceiverProcess", parse_passes("desktopReceiverProcess", output))
    verify("desktop", parse_passes("desktop", output))
    output = run(["cargo", "test", "--locked", "--manifest-path", "engine/Cargo.toml",
                  "--features", "receiver-runtime"], env)
    verify("engineReceiverRuntime", parse_passes("engineReceiverRuntime", output))
    verify("engine", parse_passes("engine", output))
    # Test doubles only; never invoke the physical receiver-probe CLI.
    output = run(["cargo", "test", "--locked", "--manifest-path", "engine/Cargo.toml",
                  "--features", "lab-receiver-grip"], env)
    verify("engineReceiverLab", parse_passes("engineReceiverLab", output))
    verify("engine", parse_passes("engine", output))
    raw_source(env)


def raw_source(env):
    # Run the actual same source under the explicit raw feature, with no
    # defaults/other experimental features. Unit/integration tests are software
    # only; skipped hardware tests remain skipped. Serial also avoids unrelated
    # local fixture-port contention. Never dispatch the physical CLI.
    output = run(["cargo", "test", "--locked", "--manifest-path", "engine/Cargo.toml",
                  "--no-default-features", "--features", "lab-raw-probe",
                  "--", "--test-threads=1"], env)
    verify("engine", parse_passes("engine", output))
    print("PASS dedicated lab-raw-probe serial software suite (no hardware CLI)")


def native_engine_pe(data):
    # Validate the actual native x64 PE before accepting feature strings.
    # Do not load/execute the candidate. Existing embedded-bundle PE audit
    # independently checks the identical engine bytes within each player.
    require(len(data) >= 64 and data[:2] == b"MZ", "invalid engine PE header")
    at = struct.unpack_from("<I", data, 60)[0]
    require(at >= 64 and at + 24 <= len(data) and data[at:at+4] == b"PE\0\0",
            "invalid engine PE signature")
    machine, sections = struct.unpack_from("<HH", data, at+4)
    optional_size = struct.unpack_from("<H", data, at+20)[0]
    opt = at + 24
    table = opt + optional_size
    require(machine == 0x8664 and 0 < sections <= 96 and optional_size >= 232
            and table + 40 * sections <= len(data)
            and struct.unpack_from("<H", data, opt)[0] == 0x20b,
            "engine is not a complete x64 PE32+")
    headers = struct.unpack_from("<I", data, opt + 60)[0]
    directories = struct.unpack_from("<I", data, opt+108)[0]
    require(table + 40 * sections <= headers <= len(data) and directories >= 15
            and data[opt+224:opt+232] == bytes(8), "invalid native engine PE layout")
    for section in range(sections):
        size, offset = struct.unpack_from("<II", data, table + section*40 + 16)
        require(size == 0 or headers <= offset <= len(data)-size, "truncated engine PE section")


def nonraw_engine_policy(data, variant):
    native_engine_pe(data)
    require(variant in NONRAW_SUITES, "unknown nonraw engine variant")
    require(RAW_CMD_MARKER in data and RAW_DISABLED_MARKER in data
            and not any(marker in data for marker in RAW_ONLY_MARKERS),
            "nonraw PE lacks explicit raw refusal or contains raw-only capability")
    expected = (DAILY_MARKER if variant == "daily" else RECEIVER_VALIDATION_MARKER if variant == "lab" else None)
    require(all((marker in data) == (marker == expected)
                for marker in (DAILY_MARKER, RECEIVER_VALIDATION_MARKER)),
            "nonraw PE variant marker mismatch")
    verify(NONRAW_SUITES[variant], {NONRAW_ANCHOR})


def raw_engine_policy(data):
    native_engine_pe(data)
    require(RAW_CMD_MARKER in data and RAW_DISABLED_MARKER not in data
            and all(marker in data for marker in RAW_ONLY_MARKERS)
            and DAILY_MARKER not in data and RECEIVER_VALIDATION_MARKER not in data,
            "standalone raw PE must contain only the explicit raw observation feature markers")
    print("PASS standalone raw PE static feature boundary (not launched, no hardware)")


def image_policy(player, bounded=True):
    data = player.read_bytes()
    require(0 < len(data) and (not bounded or len(data) <= CONTRACT["fullPlayerMaxBytes"]),
            f"{player.name}: {len(data)} exceeds full launcher budget {CONTRACT['fullPlayerMaxBytes']}")
    # Public code may contain the known hash but not the actual OEM pixels.
    pos = 0
    while (pos := data.find(b"\x89PNG\r\n\x1a\n", pos)) >= 0:
        require(hashlib.sha256(data[pos:pos + OEM_LENGTH]).hexdigest() != OEM_HASH,
                "private APEX 5 OEM photo embedded in launcher")
        pos += 8
    if bounded:
        print(f"PASS player budget/OEM boundary: {len(data)} bytes")
    else:
        print(f"PASS separate experimental candidate OEM boundary: {len(data)} bytes; ordinary/daily budget {CONTRACT['fullPlayerMaxBytes']}")


def candidate_image_policy(player, engine, variant):
    require(variant in ("daily", "lab"), "unknown candidate variant")
    # A daily-use candidate has the same size budget as the ordinary player;
    # only the separate experimental image may exceed it, with OEM checks.
    image_policy(player, bounded=(variant == "daily"))
    data = engine.read_bytes()
    expected, forbidden = ((DAILY_MARKER, RECEIVER_VALIDATION_MARKER) if variant == "daily"
                           else (RECEIVER_VALIDATION_MARKER, DAILY_MARKER))
    require(expected in data and forbidden not in data, "candidate engine variant does not match selected packaging")
    nonraw_engine_policy(data, variant)


def explicit_refusal(engine, cmd, refusal, args=()):
    # No real device, process identity, consent or physical target.
    p = subprocess.run([str(engine.resolve(strict=True)), cmd, *args],
                       timeout=10, capture_output=True, text=True, encoding="utf-8", errors="replace")
    require(p.returncode != 0 and refusal in p.stderr.lower(),
            f"release engine did not explicitly reject the wireless lab capability: {cmd}")
    print(f"PASS engine refuses {cmd} before any physical access")


def reject_lab_routes(engine):
    for cmd, refusal in (
        ("--flydigi-receiver-grip-probe-v1", "wireless grip validation is disabled in production"),
        ("--flydigi-receiver-grip-v1", "wireless continuous validation is disabled in production"),
        (HOST_FIXTURE_CMD, "wireless host ipc software fixture is disabled in production"),
        (PROCESS_DIAGNOSTIC_CMD, "flydigi process capture diagnostic is disabled in production"),
    ):
        args = () if cmd in (HOST_FIXTURE_CMD, PROCESS_DIAGNOSTIC_CMD) else ("--software-self-test",)
        explicit_refusal(engine, cmd, refusal, args)


def production_engine(engine):
    data = engine.read_bytes()
    require(RECEIVER_VALIDATION_MARKER not in data and DAILY_MARKER not in data,
            "ordinary engine advertises experimental wireless readiness")
    nonraw_engine_policy(data, "ordinary")
    reject_lab_routes(engine)
    explicit_refusal(engine, DAILY_CMD, DAILY_REFUSAL)


def daily_engine(engine):
    data = engine.read_bytes()
    require(DAILY_MARKER in data and RECEIVER_VALIDATION_MARKER not in data,
            "daily engine missing its exclusive runtime marker or contains validation marker")
    nonraw_engine_policy(data, "daily")
    reject_lab_routes(engine)
    # Parsing an EMPTY invocation must not build any lease or open hardware.
    p = subprocess.run([str(engine.resolve(strict=True)), DAILY_CMD], timeout=5,
                       capture_output=True, text=True, encoding="utf-8", errors="replace")
    require(p.returncode != 0 and "Usage: " + DAILY_CMD in p.stderr,
            "daily engine did not reject invocation lacking consent and exact target")
    print("PASS dedicated daily engine marker and missing-consent rejection (no hardware)")

def verify_dynamic_evidence(output):
    # Same real linked scheduler/drain/DSP with deterministic, synthetic
    # frames and fake owner; no process capture or physical transport.
    pattern = (r"^receiver_(dynamic|zero_position|zero_position_silence)_process_pcm_selftest=passed hardware=false "
               r"fresh_batches=(\d+) processed_frames=(\d+) nonzero_changes=(\d+) "
               r"distinct=(\d+) span_ms=(\d+) max_gap_ms=(\d+)$")
    rows = re.findall(pattern, output, re.M)
    require(len(rows) == 3 and {r[0] for r in rows} == {"dynamic", "zero_position", "zero_position_silence"},
            "linked engine lacks all three checked process PCM software scenarios")
    for mode, batches, frames, changes, distinct, span, gap in rows:
        min_batches, min_span, min_changes = (1000, 10000, 75) if mode == "dynamic" else (2995, 29000, 200)
        require(int(batches) >= min_batches and int(frames) >= min_batches * 441
                and int(changes) >= min_changes and int(distinct) >= 8
                and int(span) >= min_span and 0 < int(gap) <= 250,
                f"linked engine dynamic PCM model starved or lacked duration: {mode}")
    quiet = re.findall(r"^receiver_zero_position_silence_evidence hardware=false quiet_batches=(\d+) "
                       r"late_changes=(\d+) quiet_zero=1 final_zero=1$", output, re.M)
    require(len(quiet) == 1 and int(quiet[0][0]) == 200 and int(quiet[0][1]) >= 100,
            "linked engine lacks quiet-window zero, late dynamic recovery or terminal zero")


def lab_engine(engine):
    # Link/runtime acceptance of the separate experimental image. Never pass
    # the selection/lease/confirmation flags of either physical route.
    data = engine.read_bytes()
    require(RECEIVER_VALIDATION_MARKER in data and DAILY_MARKER not in data,
            "separate validation engine lacks its readiness marker or advertises daily output")
    nonraw_engine_policy(data, "lab")
    explicit_refusal(engine, DAILY_CMD, DAILY_REFUSAL)
    for cmd, marker in (
        ("--flydigi-receiver-grip-probe-v1", "receiver_lab_selftest=passed hardware=false"),
        ("--flydigi-receiver-grip-v1", "receiver_continuous_selftest=passed hardware=false"),
    ):
        p = subprocess.run([str(engine.resolve(strict=True)), cmd, "--software-self-test"],
                           timeout=15, capture_output=True, text=True, encoding="utf-8", errors="replace")
        require(p.returncode == 0 and marker in p.stdout.splitlines(),
                f"separate lab software-only runtime did not pass: {cmd}")
        if cmd == "--flydigi-receiver-grip-v1":
            verify_dynamic_evidence(p.stdout)
            daily = re.findall(r"^receiver_daily_virtual_fifteen_minute_selftest=passed hardware=false "
                               r"nonzero_writes=(\d+) max_level=(\d+) hard_deadline_secs=900 terminal_zero=1$",
                               p.stdout, re.M)
            require(len(daily) == 1 and int(daily[0][0]) >= 10000 and int(daily[0][1]) == 26,
                    "linked software daily model lacks bounded 900s paced dynamic evidence or terminal zero")
            terminal = "receiver_terminal_stop_race_selftest=passed hardware=false zero_priority=true fault_preserved=true"
            require(p.stdout.splitlines().count(terminal) == 1,
                    "linked software stop race lacks zero priority and preserved terminal fault evidence")
            for line in p.stdout.splitlines():
                if line.startswith(("receiver_dynamic_process_pcm_selftest=", "receiver_zero_position_process_pcm_selftest=",
                                    "receiver_zero_position_silence_process_pcm_selftest=", "receiver_zero_position_silence_evidence ",
                                    "receiver_daily_virtual_fifteen_minute_selftest=", "receiver_terminal_stop_race_selftest=")):
                    print(line)
        print(f"PASS lab runtime {cmd} (software, hardware=false)")
    # Only rejected invocations: neither contains any valid PID:BIRTH. Do
    # not run this lab-only 30s metadata capture on the CI or local host.
    for args, refusal in (([], "Usage:"),
                          (["invalid", "--confirm-process-metadata-only"], "FLYDIGI_PROCESS_CAPTURE_IDENTITY")):
        p = subprocess.run([str(engine.resolve(strict=True)), PROCESS_DIAGNOSTIC_CMD, *args],
                           timeout=5, capture_output=True, text=True, encoding="utf-8", errors="replace")
        require(p.returncode != 0 and refusal in p.stderr,
                "process metadata diagnostic did not reject missing consent or malformed target")
    print("PASS lab process metadata diagnostic rejects absent confirmation and malformed target (no capture)")


def verify_host_evidence(output, daily=False):
    suite = "receiverDailyHostIntegration" if daily else "receiverHostIntegration"
    verify(suite, parse_passes(suite, output))
    # Required evidence is emitted by the actual separately linked engine
    # and read back through the desktop's real stdout/stderr monitor. No
    # fixture-only assertion or a synthetic READY string is enough.
    prefix = "daily-" if daily else ""
    pattern = (r"FLYDIGI_RECEIVER_HOST_IPC_TEST mode=(" + prefix + r"normal|" + prefix + r"failure) hardware=false "
               r"synthetic_nonzero=(\d+) synthetic_zero=(\d+) lease_revoked=(yes|no) terminal_zero=1 same_owner=true")
    results = re.findall(pattern, output)
    require(len(results) == 2 and {r[0] for r in results} == {prefix + "normal", prefix + "failure"}
            # A healthy temporary silence/settings hold may clear first
            # and then accept genuinely fresh PCM. Count each such distinct
            # transition, but require exactly one final original-owner zero.
            and all(0 < int(z) <= int(n) and (revoked == "yes") == (mode == prefix + "failure")
                    for mode, n, z, revoked in results),
            "real host IPC fixture lacks nonzero/zero and terminal revocation evidence")


def lab_host(engine, daily=False):
    engine = engine.resolve(strict=True)
    before = hashlib.sha256(engine.read_bytes()).hexdigest()
    require(RECEIVER_VALIDATION_MARKER in engine.read_bytes(),
            "host integration needs separately linked validation engine")
    work = ROOT / "artifacts"
    work.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="receiver-host-fixtures-", dir=work) as tmp:
        # --ignored is explicit and --exact selects only this synthetic
        # fixture; never run the complete ignored set (real hardware tests).
        feature = "full,wireless-receiver-process" if daily else "full,wireless-receiver-lab"
        fixture = DAILY_HOST_TEST if daily else HOST_FIXTURE_TEST
        output = run(["cargo", "test", "--locked", "--manifest-path", "desktop/Cargo.toml",
                      "--features", feature, fixture,
                      "--", "--exact", "--ignored", "--show-output"],
                     {"BT_RECEIVER_HOST_FIXTURE_ENGINE": str(engine),
                      "TEMP": tmp, "TMP": tmp, "TMPDIR": tmp}, timeout=180)
    verify_host_evidence(output, daily)
    require(hashlib.sha256(engine.read_bytes()).hexdigest() == before,
            "separate lab engine changed during real-host software integration")
    print(f"PASS real host IPC software integration: lab engine SHA256 {before}")


def verify_driverless_ds(output, variant):
    # Same stdout contract as Desktop: after the child exits successfully,
    # exactly four complete, ordered nonempty lines. Neither an old
    # substring nor extra/duplicate/conflicting output can claim success.
    lines = [line for line in output.replace("\r\n", "\n").split("\n") if line]
    error = ("linked driverless DS evidence missing unique ordered integrated roles, "
             "9 ASB oracles, neutral barrier or terminal attach=false cleanup")
    require(len(lines) == 4, error)
    neutral, integrated, stages, cleanup = lines
    stage = re.fullmatch(
        r"FLYDIGI_MOCK_STAGE_CHECKS exact_asb=9 held_stale=true fresh_disconnect=true "
        r"terminal_polls=([0-9]+) native_feedback_roles=verified_fake zero_barriers=verified_fake "
        r"raw_lifecycle=verified_fake typed_stale=verified_fake", stages)
    barrier = re.fullmatch(
        r"FLYDIGI_DS_NEUTRAL_BARRIER disarmed_confirmations=([0-9]+) "
        r"require_ack_before_arm=true hardware_output=false", neutral)
    def u32_count(match):
        digits = (match[1].lstrip("0") or "0") if match else ""
        return int(digits) if digits and len(digits) <= 10 else 0
    polls, confirmations = u32_count(stage), u32_count(barrier)
    require(integrated == DS_DRIVERLESS_MARKER and cleanup == DS_DRIVERLESS_CLEANUP
            and 3 <= polls <= 0xffffffff and 3 <= confirmations <= 0xffffffff, error)
    verify(DS_DRIVERLESS_SUITES[variant], {DS_DRIVERLESS_MARKER, DS_NEUTRAL_BARRIER_ANCHOR})
    return polls, confirmations


def driverless_ds(padlink, engine, dll, variant, report):
    # Always the fixed synthetic script and audited library; no real endpoint,
    # HID/driver attach, game capture, user isolation record or force commands.
    padlink, engine, dll = (p.resolve(strict=True) for p in (padlink, engine, dll))
    report = report.resolve()
    require(not report.exists(), "existing driverless report left untouched")
    require(variant in DS_DRIVERLESS_SUITES, "unknown driverless candidate variant")
    files = {"padlink": padlink, "engine": engine, "viiper": dll}
    before = {k: hashlib.sha256(v.read_bytes()).hexdigest() for k,v in files.items()}
    require(before["viiper"] == VIIPER_DRIVERLESS_SHA, "driverless DLL digest is not the pinned source-built VIIPER")
    output = run([str(padlink), "--flydigi-ds-mock-loopback", str(dll), str(engine),
                  "--confirm-driverless-software-loopback"], timeout=25, preserve_stdout_line_endings=True)
    polls, neutral_confirmations = verify_driverless_ds(output, variant)
    require(before == {k: hashlib.sha256(v.read_bytes()).hexdigest() for k,v in files.items()},
            "linked driverless component changed during verification")
    report.parent.mkdir(parents=True, exist_ok=True)
    with report.open("x", encoding="utf8") as f:
        json.dump({"schema": 1, "variant": variant, "hardwareOutput": False, "attach": False,
                   "sha256": before, "exactAsb": 9, "terminalPolls": polls,
                   "neutralBarrierConfirmations": neutral_confirmations,
                   "neutralBarrierRequiresAckBeforeArm": True,
                   "strictOrderedStdout": True, "explicitTypedStaleObserved": True,
                   "integratedMarker": DS_DRIVERLESS_MARKER, "cleanupMarker": DS_DRIVERLESS_CLEANUP},
                  f, ensure_ascii=False, indent=2)
    print(f"PASS actual linked driverless DS {variant}: {before}; no hardware output or driver attach")


def verify_browser(report, player, variant="ordinary"):
    result = json.loads(report.read_text("utf8"))
    require(result.get("summary") == "PASS" and result.get("issues") == [], "E2E failed or missing")
    require(result.get("exe_sha256") == hashlib.sha256(player.read_bytes()).hexdigest(),
            "browser report is for a different launcher")
    checks = result["checks"]
    require(checks and all(c.get("pass") is True for c in checks), "incomplete browser checks")
    require(result.get("variant") == variant and result.get("isolated_no_device") is True,
            "packaged E2E must be the matched isolated non-device variant")
    suite = {"ordinary": "browser", "daily": "browserReceiverProcess", "lab": "browserReceiverLab"}[variant]
    verify(suite, {c["name"] for c in checks})


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    subs = cli.add_subparsers(dest="phase", required=True)
    subs.add_parser("source")
    subs.add_parser("raw-source")
    raw = subs.add_parser("raw-engine")
    raw.add_argument("engine", type=Path)
    nonraw = subs.add_parser("nonraw-engine")
    nonraw.add_argument("engine", type=Path)
    nonraw.add_argument("--variant", required=True, choices=tuple(NONRAW_SUITES))
    lab = subs.add_parser("lab-engine")
    lab.add_argument("engine", type=Path)
    daily = subs.add_parser("daily-engine")
    daily.add_argument("engine", type=Path)
    ds = subs.add_parser("ds-driverless")
    ds.add_argument("padlink", type=Path)
    ds.add_argument("engine", type=Path)
    ds.add_argument("dll", type=Path)
    ds.add_argument("--variant", required=True, choices=tuple(DS_DRIVERLESS_SUITES))
    ds.add_argument("--report", type=Path, required=True)
    browser = subs.add_parser("browser")
    browser.add_argument("report", type=Path)
    browser.add_argument("player", type=Path)
    browser.add_argument("--variant", choices=("ordinary", "daily", "lab"), default="ordinary")
    pkg = subs.add_parser("player")
    pkg.add_argument("player", type=Path)
    pkg.add_argument("engine", type=Path)
    candidate = subs.add_parser("candidate-player")
    candidate.add_argument("player", type=Path)
    candidate.add_argument("engine", type=Path)
    candidate.add_argument("--variant", required=True, choices=("daily","lab"))
    args = cli.parse_args()
    validate_contract(CONTRACT)
    if args.phase == "source":
        source()
    elif args.phase == "raw-source":
        work = ROOT / "artifacts"
        work.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="raw-contract-fixtures-", dir=work) as tmp:
            raw_source({"TEMP": tmp, "TMP": tmp, "TMPDIR": tmp})
    elif args.phase == "raw-engine":
        raw_engine_policy(args.engine.read_bytes())
    elif args.phase == "nonraw-engine":
        nonraw_engine_policy(args.engine.read_bytes(), args.variant)
    elif args.phase == "lab-engine":
        lab_engine(args.engine)
        lab_host(args.engine)
        lab_host(args.engine, daily=True)
    elif args.phase == "daily-engine":
        daily_engine(args.engine)
    elif args.phase == "ds-driverless":
        driverless_ds(args.padlink, args.engine, args.dll, args.variant, args.report)
    elif args.phase == "browser":
        verify_browser(args.report, args.player, args.variant)
    elif args.phase == "candidate-player":
        candidate_image_policy(args.player, args.engine, args.variant)
    else:
        image_policy(args.player)
        production_engine(args.engine)


if __name__ == "__main__":
    main()
