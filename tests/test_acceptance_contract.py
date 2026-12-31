# SPDX-License-Identifier: GPL-3.0-only
"""The negative tests must fail closed without a device, external network or executable."""
import contextlib
import hashlib
import io
import json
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

    def test_another_module_cannot_impersonate_a_missing_assertion(self):
        fixture = {"contracts": [{"id": "fixture", "mustPass": {"padlink": ["feedback::cleanup"]}}]}
        actual = gate.parse_passes("padlink", "test unrelated::cleanup ... ok\ntest feedback::cleanup ... ignored\n")
        with patch.object(gate, "CONTRACT", fixture), self.assertRaisesRegex(ValueError, "feedback::cleanup"):
            gate.verify("padlink", actual)

    def test_budget(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "fixture.bin"
            p.write_bytes(b"x" * 8)
            with patch.dict(gate.CONTRACT, fullPlayerMaxBytes=7), self.assertRaisesRegex(ValueError, "budget"):
                gate.image_policy(p)

    def test_packaged_browser_evidence_is_bound_to_file_and_complete(self):
        with tempfile.TemporaryDirectory() as tmp:
            p, r = Path(tmp) / "player", Path(tmp) / "report"
            p.write_bytes(b"fixture")
            cases = sorted({t for c in gate.CONTRACT["contracts"] for t in c["mustPass"].get("browser", [])})
            report = {"exe_sha256": hashlib.sha256(p.read_bytes()).hexdigest(), "summary": "PASS", "issues": [],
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
        args = [str(exe.resolve()), "--flydigi-receiver-grip-probe-v1", "--software-self-test"]
        for code, err in ((0, "wireless grip validation is disabled in production"), (1, "invalid path"),
                          (1, "configuration error")):
            with patch.object(gate.subprocess, "run", return_value=subprocess.CompletedProcess(args, code, "", err)) as run:
                with self.assertRaisesRegex(ValueError, "release engine did not explicitly reject"):
                    gate.production_engine(exe)
                self.assertEqual(run.call_args.args[0], args)
        with patch.object(gate.subprocess, "run", return_value=subprocess.CompletedProcess(args, 1, "",
                "Wireless grip validation is disabled in production")):
            gate.production_engine(exe)

    def test_readonly_low_label_blocks_without_any_attempt_to_repair(self):
        with patch.object(launch, "integrity", return_value=4096), self.assertRaisesRegex(ValueError, "os error 5"):
            launch.check_label(Path("fixture"))


if __name__ == "__main__":
    unittest.main()
