# SPDX-License-Identifier: GPL-3.0-only
import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import feedback_collect as collect
import feedback_evidence as evidence

TOOL = ROOT / "tools" / "feedback_evidence.py"

SPEC_HTML = """<!doctype html><html><body>
<section id="s1"><table>
<tr><td>G01</td><td>—</td><td>诊断</td><td>记录</td></tr>
<tr><td>E02</td><td>—</td><td>回放</td><td>一致</td></tr>
<tr><td>A07</td><td>—</td><td>真机</td><td>待验证</td></tr>
<tr><td>Z01</td><td>—</td><td>证据</td><td>可追溯</td></tr>
</table></section>
<section id="s7"><table>
<tr><td>Z02</td><td>—</td><td>验收</td><td>导入</td></tr>
</table></section>
</body></html>
"""


def root_hash():
    exe = ROOT / "BT-Haptics.exe"
    if exe.is_file():
        return hashlib.sha256(exe.read_bytes()).hexdigest().upper()
    return "A" * 64


class EvidenceTests(unittest.TestCase):
    def make_case(self, temp, tasks, run_id="test-run"):
        temp = Path(temp)
        spec = temp / "spec.html"
        spec.write_text(SPEC_HTML, encoding="utf-8")
        logs = temp / "logs"
        logs.mkdir(exist_ok=True)
        results = {
            "schema": "bt-feedback-results-v1",
            "runId": run_id,
            "generatedAt": "2026-12-27T12:00:00Z",
            "environment": {"task": "test", "real_device_tested": False},
            "build": {"root_exe_sha256": root_hash()},
            "tasks": tasks,
        }
        results_path = temp / "results.json"
        results_path.write_text(json.dumps(results, ensure_ascii=False), encoding="utf-8")
        return temp, spec, results_path

    def run_tool(self, temp, spec, results_path, run_id="test-run"):
        base = temp / "feedback"
        final = temp / f"final-{run_id}"
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--results", str(results_path), "--final", str(final),
             "--spec", str(spec), "--base", str(base)],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
            encoding="utf-8", errors="replace",
        )
        return proc, base, final

    def test_valid_results_and_manual_state_are_recorded_with_actual_exit_codes(self):
        with tempfile.TemporaryDirectory() as temp:
            temp = Path(temp)
            (temp / "logs" / "e02.log").parent.mkdir(parents=True, exist_ok=True)
            (temp / "logs" / "e02.log").write_text("PASS: KP40E live diff 0\n", encoding="utf-8")
            build = root_hash()
            tasks = {
                "G01": {
                    "state": "离线通过",
                    "commands": [{"command": "git rev-parse HEAD", "exitCode": 0,
                                  "startedAt": "2026-12-27T11:00:00Z", "durationMs": 5,
                                  "build": build}],
                    "assertions": [{"name": "head recorded", "passed": True, "detail": "eabcb26"}],
                    "actual": "recorded", "gap": "no real device",
                },
                "E02": {
                    "state": "离线通过",
                    "commands": [{"command": "python tools/kp40e_replay.py --live", "exitCode": 0,
                                  "startedAt": "2026-12-27T11:01:00Z", "durationMs": 1200,
                                  "build": build, "logFile": "logs/e02.log"}],
                    "assertions": [{"name": "live diff zero", "passed": True, "detail": "max diff 0"}],
                    "measured": ["PASS: KP40E live diff 0"], "actual": "ok", "gap": "offline only",
                },
                "A07": {"state": "待真机", "actual": "not run", "gap": "needs hardware"},
            }
            temp, spec, results_path = self.make_case(temp, tasks)
            proc, base, final = self.run_tool(temp, spec, results_path)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            runs = json.loads((base / "acceptance" / "runs.json").read_text(encoding="utf-8"))
            self.assertEqual(runs["tasks"]["E02"]["state"], "离线通过")
            self.assertEqual(runs["tasks"]["E02"]["commands"][0]["exitCode"], 0)
            self.assertEqual(runs["tasks"]["E02"]["commands"][0]["startedAt"], "2026-12-27T11:01:00Z")
            self.assertEqual(runs["tasks"]["E02"]["commands"][0]["build"], build)
            self.assertEqual(runs["tasks"]["A07"]["state"], "待真机")
            self.assertEqual(runs["tasks"]["A07"]["status"], "manual")
            progress = json.loads((base / "acceptance" / "BT-Haptics-spec-progress.json").read_text(encoding="utf-8"))
            states = {t["id"]: t["state"] for t in progress["tasks"]}
            self.assertEqual(states["E02"], "离线通过")
            self.assertEqual(states["A07"], "待真机")
            # Missing task input is unverified, never passed.
            self.assertEqual(states["Z02"], "未开始")
            note = next(t["note"] for t in progress["tasks"] if t["id"] == "Z02")
            self.assertIn("未验证", note)
            self.assertTrue((base / "E02" / "test-run" / "expected-vs-actual.md").is_file())

    def test_failure_log_nonzero_exit_and_missing_assertions_mark_rework(self):
        with tempfile.TemporaryDirectory() as temp:
            temp = Path(temp)
            build = root_hash()
            (temp / "logs").mkdir()
            (temp / "logs" / "fake.log").write_text(
                "FAILED E02 RuntimeError: offline vs live replay differs by 97\n", encoding="utf-8"
            )
            tasks = {
                "G01": {
                    "state": "离线通过",
                    "commands": [{"command": "git status", "exitCode": 0,
                                  "startedAt": "2026-12-27T11:00:00Z", "build": build}],
                    "assertions": [{"name": "clean", "passed": True}],
                },
                "E02": {
                    "state": "离线通过",
                    "commands": [{"command": "python tools/kp40e_replay.py --live", "exitCode": 0,
                                  "startedAt": "2026-12-27T11:01:00Z", "build": build,
                                  "logFile": "logs/fake.log"}],
                    "assertions": [{"name": "live diff zero", "passed": True}],
                },
                "Z01": {
                    "state": "离线通过",
                    "commands": [{"command": "cargo test", "exitCode": 2,
                                  "startedAt": "2026-12-27T11:02:00Z", "build": build}],
                    "assertions": [{"name": "tests", "passed": True}],
                },
                "Z02": {
                    "state": "离线通过",
                    "commands": [{"command": "python tools/feedback_evidence.py", "exitCode": 0,
                                  "startedAt": "2026-12-27T11:03:00Z", "build": build}],
                },
            }
            temp, spec, results_path = self.make_case(temp, tasks)
            proc, base, final = self.run_tool(temp, spec, results_path)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            progress = json.loads((base / "acceptance" / "BT-Haptics-spec-progress.json").read_text(encoding="utf-8"))
            states = {t["id"]: t["state"] for t in progress["tasks"]}
            notes = {t["id"]: t["note"] for t in progress["tasks"]}
            self.assertEqual(states["G01"], "离线通过")
            self.assertEqual(states["E02"], "需返工")
            self.assertIn("失败标记", notes["E02"])
            self.assertEqual(states["Z01"], "需返工")
            self.assertIn("退出码 2", notes["Z01"])
            self.assertEqual(states["Z02"], "需返工")
            self.assertIn("缺少必需断言", notes["Z02"])

    def test_explicit_failure_and_manual_states_cannot_be_upgraded(self):
        with tempfile.TemporaryDirectory() as temp:
            command = {"command": "check", "exitCode": 0, "startedAt": "2026-12-27T11:00:00Z", "build": root_hash()}
            ok = {"commands": [command], "assertions": [{"name": "ok", "passed": True}]}
            tasks = {"G01": {**ok, "state": "需返工"}, "E02": {**ok, "state": "待真机"},
                     "Z01": {"state": "需返工"},
                     "Z02": {**ok, "state": "离线通过", "commands": [{"exitCode": 2}]}}
            temp, spec, path = self.make_case(temp, tasks)
            proc, _, final = self.run_tool(temp, spec, path)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            rows = json.loads((final / "BT-Haptics-spec-progress.json").read_text("utf8"))["tasks"]
            self.assertEqual({t["id"]: t["state"] for t in rows},
                             {"G01": "需返工", "E02": "待真机", "A07": "未开始", "Z01": "需返工", "Z02": "需返工"})

    def test_failure_evidence_survives_incomplete_records(self):
        with tempfile.TemporaryDirectory() as temp:
            command = {"command": "test", "startedAt": "2026-12-27T11:00:00Z", "build": root_hash()}
            ok = [{"name": "test", "passed": True}]
            tasks = {
                "G01": {"commands": [{**command, "output": "FAILED"}], "assertions": ok},
                "E02": {"commands": [{**command, "exitCode": 0, "output": "start", "logTail": "FAILED"}], "assertions": ok},
                "Z01": {"assertions": [{"name": "test", "passed": False}]},
                "Z02": {"commands": [{**command, "exitCode": 0, "logFile": 123}], "assertions": ok},
            }
            temp, spec, path = self.make_case(temp, tasks)
            proc, _, final = self.run_tool(temp, spec, path)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            rows = json.loads((final / "BT-Haptics-spec-progress.json").read_text("utf8"))["tasks"]
            states = {t["id"]: t["state"] for t in rows}
            for task in ("G01", "E02", "Z01"):
                self.assertEqual(states[task], "需返工")
            self.assertEqual(states["Z02"], "未开始")

    def test_install_requires_opt_in_and_preserves_previous_launcher(self):
        with tempfile.TemporaryDirectory() as temp:
            rec = Mock(out=Path(temp))
            rec.run.return_value = (0, "")
            exe = rec.out / "launcher.exe"
            exe.write_bytes(b"old")
            backup = rec.out / "BT-Haptics.previous.exe"
            _, record = collect.publish(rec, "test.dll", exe)
            self.assertFalse(record["install_root"])
            self.assertIsNone(record["root_backup"])
            self.assertEqual(record["previous_root_exe_sha256"], collect.sha256_file(exe))
            self.assertNotIn("-InstallRoot", rec.run.call_args.args[2])
            self.assertFalse(backup.exists())
            _, record = collect.publish(rec, "test.dll", exe, True)
            self.assertTrue(record["install_root"])
            self.assertEqual(record["root_backup"], backup.name)
            self.assertEqual(record["previous_root_exe_sha256"], collect.sha256_file(backup))
            self.assertIn("-InstallRoot", rec.run.call_args.args[2])
            self.assertEqual(backup.read_bytes(), b"old")
            with self.assertRaises(FileExistsError):
                collect.publish(rec, "test.dll", exe, True)
            self.assertEqual(rec.run.call_count, 2)
            self.assertNotIn(str(Path.home()), collect.redact(str(Path.home() / "demo")))
            for ending in ("", "\r\n", "\r\r\n"):
                self.assertEqual(collect.redact(r"SHA256   X   G:\checkout\trunc…" + ending).strip(),
                                 "SHA256   X   <path>")

    def test_install_rolls_back_on_failure_with_and_without_previous_exe(self):
        for old in (None, b"old"):
            with tempfile.TemporaryDirectory() as temp, patch.object(collect, "ROOT", Path(temp)):
                root = Path(temp) / "BT-Haptics.exe"
                if old:
                    root.write_bytes(old)
                out = Path(temp) / "run"
                candidate = out / f"local-{collect.TOOL_VERSION}/player/BT-Haptics.exe"
                def fail_after_install(*args, **kwargs):
                    candidate.parent.mkdir(parents=True)
                    candidate.write_bytes(b"new")
                    root.write_bytes(b"new")
                    raise SystemExit("broken")
                with patch.object(collect.Recorder, "run", side_effect=fail_after_install):
                    with self.assertRaisesRegex(SystemExit, "broken"):
                        collect.main(["--install-root", "--out", str(out), "--vendor", temp, "--libviiper", __file__])
                self.assertEqual(root.read_bytes() if root.exists() else None, old)

    def test_installed_evidence_checks_root_candidate_and_backup(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            root = out / "root.exe"
            root.write_bytes(b"old")
            rec = Mock(out=out)
            rec.run.return_value = (0, "")
            _, record = collect.publish(rec, "test.dll", root, True)
            record["version"] = collect.TOOL_VERSION
            candidate = out / f"local-{collect.TOOL_VERSION}/player/BT-Haptics.exe"
            candidate.parent.mkdir(parents=True)
            candidate.write_bytes(b"new")
            root.write_bytes(b"new")
            sha = collect.sha256_file(root)
            build = {"root_exe_sha256": sha, "candidate_sha256": sha}
            self.assertFalse(evidence.installation_errors(record, build, out, root))
            self.assertTrue(evidence.installation_errors(record, {"candidate_sha256":sha}, out, root))
            for path in (root, candidate, out / record["root_backup"]):
                saved = path.read_bytes()
                path.write_bytes(b"changed")
                self.assertTrue(evidence.installation_errors(record, build, out, root))
                if path != candidate:
                    with self.assertRaises(RuntimeError):
                        collect.rollback_install(out, root, record)
                path.write_bytes(saved)

    def test_collection_derives_states_and_keeps_manual_tasks(self):
        build = "A" * 64
        tasks = {"G01":{"commands":[{"command":"test","exitCode":1,"startedAt":"today","build":build}],
                        "assertions":[{"name":"check","passed":True}]}, "A07":{"state":"待真机"}}
        self.assertEqual(collect.derive_states(tasks, Path("."), build, []), ["G01"])
        self.assertEqual(tasks["G01"]["state"], "需返工")
        self.assertEqual(tasks["A07"]["state"], "待真机")

    def test_reference_never_exports_base_username(self):
        with tempfile.TemporaryDirectory() as temp:
            user = Path(temp) / "Users" / "private-name"
            user.mkdir(parents=True)
            _, spec, results = self.make_case(user, {})
            final = user / "final"
            subprocess.run([sys.executable, str(TOOL), "--base", str(user), "--final", str(final),
                            "--results", str(results), "--spec", str(spec)], check=True, capture_output=True)
            self.assertNotIn("private-name", (final / "runs.json").read_text(encoding="utf8"))

    def test_standalone_candidate_with_different_root_and_dynamic_version(self):
        with tempfile.TemporaryDirectory() as temp:
            build = hashlib.sha256(b"candidate").hexdigest().upper()
            tasks = {"G01": {"state": "离线通过", "commands": [{"command": "check", "exitCode": 0,
                              "startedAt": "2026-12-27T11:00:00Z", "build": build}],
                              "assertions": [{"name": "ok", "passed": True}]}}
            temp, spec, path = self.make_case(temp, tasks)
            record = json.loads(path.read_text("utf8"))
            record["build"] = {"candidate_sha256": build}
            record["environment"].update(version="9.9.9", head="1234567", review_baseline={"reviewed_head": "abcd123"})
            path.write_text(json.dumps(record), encoding="utf8")
            player = temp / "final-test-run/local-9.9.9/player/BT-Haptics.exe"
            player.parent.mkdir(parents=True)
            player.write_bytes(b"candidate")
            proc, _, final = self.run_tool(temp, spec, path)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            result = json.loads((final / "BT-Haptics-spec-progress.json").read_text("utf8"))
            self.assertEqual(result["headAtReview"], "abcd123")
            self.assertEqual(result["tasks"][0]["state"], "离线通过")
            self.assertNotIn(str(temp).replace(chr(92), chr(92)*2), (final / "runs.json").read_text("utf8"))

    def test_mismatched_candidate_invalidates_passing_command(self):
        with tempfile.TemporaryDirectory() as temp:
            build = root_hash()
            tasks = {"G01": {"state": "离线通过", "commands": [{"command": "check", "exitCode": 0,
                              "startedAt": "2026-12-27T11:00:00Z", "build": build}],
                              "assertions": [{"name": "ok", "passed": True}]}}
            temp, spec, path = self.make_case(temp, tasks)
            record = json.loads(path.read_text("utf8"))
            record["build"]["candidate_sha256"] = ("0" if build[0] != "0" else "1") + build[1:]
            path.write_text(json.dumps(record), encoding="utf8")
            proc, _, final = self.run_tool(temp, spec, path)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            rows = json.loads((final / "BT-Haptics-spec-progress.json").read_text("utf8"))["tasks"]
            task = next(t for t in rows if t["id"] == "G01")
            self.assertEqual(task["state"], "需返工")
            self.assertIn("candidate_sha256", task["note"])

    def test_missing_exit_code_is_unverified_and_rerun_does_not_overwrite(self):
        with tempfile.TemporaryDirectory() as temp:
            temp = Path(temp)
            build = root_hash()
            tasks = {
                "G01": {
                    "state": "离线通过",
                    "commands": [{"command": "git status", "startedAt": "2026-12-27T11:00:00Z",
                                  "build": build}],
                    "assertions": [{"name": "clean", "passed": True}],
                },
            }
            temp, spec, results_path = self.make_case(temp, tasks)
            proc, base, final = self.run_tool(temp, spec, results_path)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            progress = json.loads((base / "acceptance" / "BT-Haptics-spec-progress.json").read_text(encoding="utf-8"))
            task = next(t for t in progress["tasks"] if t["id"] == "G01")
            self.assertEqual(task["state"], "未开始")
            self.assertIn("未验证", task["note"])
            self.assertIn("exitCode", task["note"])
            # Same run id again must refuse instead of overwriting run records.
            proc2, _, _ = self.run_tool(temp, spec, results_path)
            self.assertNotEqual(proc2.returncode, 0)
            self.assertIn("refusing to overwrite", proc2.stderr)


if __name__ == "__main__":
    unittest.main()
