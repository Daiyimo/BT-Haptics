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
SUITES = {"desktop", "engine", "padlink", "engineReceiverLab", "web", "browser"}
OEM_HASH = "923464e07dabe43a2feb8b2606337b5a5968b4562b69f3a2730066e6fcf4f320"
OEM_LENGTH = 146667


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


def run(command, env=None):
    print("+", subprocess.list2cmdline(list(map(str, command))), flush=True)
    p = subprocess.run(command, cwd=ROOT, env={**os.environ, "CARGO_TERM_COLOR": "never",
                       "NO_COLOR": "1", "PYTHONUTF8": "1", **(env or {})}, stdout=subprocess.PIPE,
                       stderr=subprocess.STDOUT, encoding="utf-8", errors="replace")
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
    # Test doubles only; never invoke the physical receiver-probe CLI.
    output = run(["cargo", "test", "--locked", "--manifest-path", "engine/Cargo.toml",
                  "--features", "lab-receiver-grip", "receiver"], env)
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
    p = subprocess.run([str(engine.resolve(strict=True)), "--flydigi-receiver-grip-probe-v1",
                        "--software-self-test"], timeout=10, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    require(p.returncode != 0 and "wireless grip validation is disabled in production" in p.stderr.lower(),
            "release engine did not explicitly reject the wireless lab capability")
    print("PASS production engine rejects wireless lab before any physical access")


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
    elif args.phase == "browser":
        verify_browser(args.report, args.player)
    else:
        image_policy(args.player)
        production_engine(args.engine)


if __name__ == "__main__":
    main()
