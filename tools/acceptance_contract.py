# SPDX-License-Identifier: GPL-3.0-only
"""Run the real regression suites once. Absence/SKIP of a release contract is failure."""
import argparse
import hashlib
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CONTRACT = json.loads((ROOT / "tests/acceptance-contract.json").read_text("utf-8"))
SUITES = {"desktop", "engine", "padlink", "engineReceiverLab", "desktopReceiverLab", "receiverHostIntegration", "web", "browser"}
OEM_HASH = "923464e07dabe43a2feb8b2606337b5a5968b4562b69f3a2730066e6fcf4f320"
OEM_LENGTH = 146667
RECEIVER_VALIDATION_MARKER = b'FLYDIGI_RECEIVER_VALIDATION_READY'
HOST_FIXTURE_CMD = '--self-test-wireless-host-monitor-v1'
HOST_FIXTURE_TEST = 'session::tests::receiver_validation_host_monitor_real_engine_fixture'
PROCESS_DIAGNOSTIC_CMD = '--flydigi-process-capture-diagnostic-v1'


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
    print(f"PASS {suite} acceptance anchors ({len(actual)} distinct passing checks)")


def parse_passes(suite, output):
    if suite == "web":
        return {m[1] for m in re.finditer(r"^ok \d+ - (.+?)\s*$", output, re.M)
                if not re.search(r"\s#\s*(SKIP|TODO)\b", m[1], re.I)}
    return {m[1] for m in re.finditer(r"^test (\S+) \.\.\. ok\s*$", output, re.M)}


def run(command, env=None, timeout=None):
    print("+", subprocess.list2cmdline(list(map(str, command))), flush=True)
    p = subprocess.run(command, cwd=ROOT, env={**os.environ, "CARGO_TERM_COLOR": "never",
                       "NO_COLOR": "1", "PYTHONUTF8": "1", **(env or {})}, stdout=subprocess.PIPE,
                       stderr=subprocess.STDOUT, encoding="utf-8", errors="replace", timeout=timeout)
    print(p.stdout, flush=True)
    p.check_returncode()
    return p.stdout


def source():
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
    # Test doubles only; never invoke the physical receiver-probe CLI.
    output = run(["cargo", "test", "--locked", "--manifest-path", "engine/Cargo.toml",
                  "--features", "lab-receiver-grip"], env)
    verify("engineReceiverLab", parse_passes("engineReceiverLab", output))


def image_policy(player):
    data = player.read_bytes()
    require(0 < len(data) <= CONTRACT["fullPlayerMaxBytes"],
            f"{player.name}: {len(data)} exceeds full launcher budget {CONTRACT['fullPlayerMaxBytes']}")
    # Public code may contain the known hash but not the actual OEM pixels.
    pos = 0
    while (pos := data.find(b"\x89PNG\r\n\x1a\n", pos)) >= 0:
        require(hashlib.sha256(data[pos:pos + OEM_LENGTH]).hexdigest() != OEM_HASH,
                "private APEX 5 OEM photo embedded in launcher")
        pos += 8
    print(f"PASS player budget/OEM boundary: {len(data)} bytes")


def production_engine(engine):
    # Even an accidentally included lab binary can only hit its mock path here.
    # No physical HID paths, identities, pulse flags, or confirmations are supplied.
    require(RECEIVER_VALIDATION_MARKER not in engine.read_bytes(),
            "ordinary engine advertises experimental wireless readiness")
    for cmd, refusal in (
        ("--flydigi-receiver-grip-probe-v1", "wireless grip validation is disabled in production"),
        ("--flydigi-receiver-grip-v1", "wireless continuous validation is disabled in production"),
        (HOST_FIXTURE_CMD, "wireless host ipc software fixture is disabled in production"),
        (PROCESS_DIAGNOSTIC_CMD, "flydigi process capture diagnostic is disabled in production"),
    ):
        args = [] if cmd in (HOST_FIXTURE_CMD, PROCESS_DIAGNOSTIC_CMD) else ["--software-self-test"]
        p = subprocess.run([str(engine.resolve(strict=True)), cmd, *args],
                           timeout=10, capture_output=True, text=True, encoding="utf-8", errors="replace")
        require(p.returncode != 0 and refusal in p.stderr.lower(),
                f"release engine did not explicitly reject the wireless lab capability: {cmd}")
        print(f"PASS production engine rejects {cmd} before any physical access")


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
    require(RECEIVER_VALIDATION_MARKER in engine.read_bytes(),
            "separate validation engine lacks its readiness marker")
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
            for line in p.stdout.splitlines():
                if line.startswith(("receiver_dynamic_process_pcm_selftest=", "receiver_zero_position_process_pcm_selftest=",
                                    "receiver_zero_position_silence_process_pcm_selftest=", "receiver_zero_position_silence_evidence ")):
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


def verify_host_evidence(output):
    verify("receiverHostIntegration", parse_passes("receiverHostIntegration", output))
    # Required evidence is emitted by the actual separately linked engine
    # and read back through the desktop's real stdout/stderr monitor. No
    # fixture-only assertion or a synthetic READY string is enough.
    pattern = (r"FLYDIGI_RECEIVER_HOST_IPC_TEST mode=(normal|failure) hardware=false "
               r"synthetic_nonzero=(\d+) synthetic_zero=(\d+) lease_revoked=(yes|no)")
    results = re.findall(pattern, output)
    require(len(results) == 2 and {r[0] for r in results} == {"normal", "failure"}
            and all(int(n) > 0 and int(z) > 0 and (revoked == "yes") == (mode == "failure")
                    for mode, n, z, revoked in results),
            "real host IPC fixture lacks nonzero/zero and terminal revocation evidence")


def lab_host(engine):
    engine = engine.resolve(strict=True)
    before = hashlib.sha256(engine.read_bytes()).hexdigest()
    require(RECEIVER_VALIDATION_MARKER in engine.read_bytes(),
            "host integration needs separately linked validation engine")
    work = ROOT / "artifacts"
    work.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="receiver-host-fixtures-", dir=work) as tmp:
        # --ignored is explicit and --exact selects only this synthetic
        # fixture; never run the complete ignored set (real hardware tests).
        output = run(["cargo", "test", "--locked", "--manifest-path", "desktop/Cargo.toml",
                      "--features", "full,wireless-receiver-lab", HOST_FIXTURE_TEST,
                      "--", "--exact", "--ignored", "--show-output"],
                     {"BT_RECEIVER_HOST_FIXTURE_ENGINE": str(engine),
                      "TEMP": tmp, "TMP": tmp, "TMPDIR": tmp}, timeout=180)
    verify_host_evidence(output)
    require(hashlib.sha256(engine.read_bytes()).hexdigest() == before,
            "separate lab engine changed during real-host software integration")
    print(f"PASS real host IPC software integration: lab engine SHA256 {before}")


def verify_browser(report, player):
    result = json.loads(report.read_text("utf8"))
    require(result.get("summary") == "PASS" and result.get("issues") == [], "E2E failed or missing")
    require(result.get("exe_sha256") == hashlib.sha256(player.read_bytes()).hexdigest(),
            "browser report is for a different launcher")
    checks = result["checks"]
    require(checks and all(c.get("pass") is True for c in checks), "incomplete browser checks")
    verify("browser", {c["name"] for c in checks})


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    subs = cli.add_subparsers(dest="phase", required=True)
    subs.add_parser("source")
    lab = subs.add_parser("lab-engine")
    lab.add_argument("engine", type=Path)
    browser = subs.add_parser("browser")
    browser.add_argument("report", type=Path)
    browser.add_argument("player", type=Path)
    pkg = subs.add_parser("player")
    pkg.add_argument("player", type=Path)
    pkg.add_argument("engine", type=Path)
    args = cli.parse_args()
    validate_contract(CONTRACT)
    if args.phase == "source":
        source()
    elif args.phase == "lab-engine":
        lab_engine(args.engine)
        lab_host(args.engine)
    elif args.phase == "browser":
        verify_browser(args.report, args.player)
    else:
        image_policy(args.player)
        production_engine(args.engine)


if __name__ == "__main__":
    main()
