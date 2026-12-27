# SPDX-License-Identifier: GPL-3.0-only
"""Validate recorded verification results and generate acceptance evidence.

Usage:
  python tools/feedback_evidence.py --results artifacts/feedback/<run>/results.json \
      --final artifacts/feedback/<run> [--spec path/to/Spec.html] [--base artifacts/feedback]

The results JSON is the only source of pass/fail states, exit codes, build
hashes and timestamps. Missing inputs are recorded as unverified (mapped to the
importable state "未开始" with an explicit "未验证" note because the interactive
acceptance table only accepts its fixed state list). Non-zero exit codes,
missing assertions, failed assertions or failure markers in captured logs
produce "需返工". Existing run directories are never overwritten.

Results schema (bt-feedback-results-v1):
{
  "schema": "bt-feedback-results-v1",
  "runId": "20261227-153000",
  "generatedAt": "2026-12-27T15:30:00Z",
  "environment": { ... },
  "build": {"candidate_sha256": "...", ...},
  "tasks": {
    "E02": {
      "state": "离线通过",              # or "受限交付" / manual states
      "commands": [{"command": "...", "exitCode": 0, "startedAt": "...",
                    "durationMs": 12, "build": "...", "logFile": "logs/e02.log"}],
      "assertions": [{"name": "...", "passed": true, "detail": "..."}],
      "measured": ["PASS: ..."], "actual": "...", "gap": "..."
    },
    "A07": {"state": "待真机", "actual": "...", "gap": "..."}
  }
}
"""
import argparse
import hashlib
import html
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
RUN_SCHEMA = "bt-feedback-results-v1"
SECTIONS = ["共用诊断", "A · 鲲鹏 20", "B · 匹诺曹", "C · 蜘蛛侠", "D · GTA 灯效", "E · 格鲁德", "验收与发布"]
ALLOWED_STATES = ["未开始", "进行中", "离线通过", "待真机", "缺资料", "受限交付", "已验收", "需返工"]
MANUAL_STATES = {"未开始", "进行中", "待真机", "缺资料", "受限交付", "已验收"}
FAILURE_MARKERS = re.compile(
    r"(?m)^(?:\s*FAILED\b|error: test failed\b|test result: FAILED\b|thread '[^']+' panicked at\b)"
)

SETTINGS = {
    "redacted": True,
    "note": "No real device identifiers, serials, tokens, user directories or full HID paths are stored.",
    "contracts": {"settingsBytes": 1552, "dsControlMapBytes": 32, "asbInputBytes": 33, "b2FeedbackBytes": 25, "asbOutputPayloadBytes": 30},
    "limits": {"maxPresets": 200, "presetImportBytes": 2097152, "pulseBudgetMsPerSecond": 650, "pulseReleaseMs": 150, "pulseExpiryMs": 350, "nativeContinuousPulseCutoffMs": 650},
}

TRACE = [
    {"kind": "contract-sample", "synthetic": True, "note": "example event shape, not a real session capture", "runId": "sample-run", "seq": 1, "tMonoMs": 0, "source": "engine", "layer": "audioIn", "side": None, "mode": None, "result": "ready", "reason": None},
    {"synthetic": True, "runId": "sample-run", "seq": 2, "tMonoMs": 250, "source": "engine", "layer": "gatedOut", "side": "L grip", "mode": None, "result": "rise", "reason": None},
    {"synthetic": True, "runId": "sample-run", "seq": 3, "tMonoMs": 300, "source": "bridge", "layer": "submitted", "side": None, "mode": None, "result": "sample", "reason": None},
    {"synthetic": True, "runId": "sample-run", "seq": 4, "tMonoMs": 310, "source": "bridge", "layer": "scheduled", "side": None, "mode": None, "result": "sample", "reason": None},
    {"synthetic": True, "runId": "sample-run", "seq": 5, "tMonoMs": 400, "source": "engine", "layer": "writeOk", "side": None, "mode": None, "result": "unconfirmed", "reason": "clear_unconfirmed"},
]


def sha256_file(path):
    return hashlib.sha256(path.read_bytes()).hexdigest().upper()


def dump(path, obj):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(obj, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def parse_spec_rows(spec_path):
    text = pathlib.Path(spec_path).read_text(encoding="utf-8")
    parts = re.split(r'<section id="s(\d+)">', text)
    rows = []
    strip = lambda s: html.unescape(re.sub(r"<[^>]+>", "", s)).strip()
    for i in range(1, len(parts), 2):
        index = int(parts[i])
        body = parts[i + 1].split("</section>")[0]
        section = SECTIONS[index - 1] if 1 <= index <= len(SECTIONS) else "决策总表"
        for tr in re.findall(r"<tr>(.*?)</tr>", body, re.S):
            cells = [strip(c) for c in re.findall(r"<td>(.*?)</td>", tr, re.S)]
            if len(cells) == 4 and re.fullmatch(r"[A-Z]\d\d", cells[0]):
                rows.append({"id": cells[0], "section": section, "depends": cells[1], "action": cells[2], "acceptance": cells[3]})
    return rows


def default_spec_path():
    candidates = [
        ROOT.parent / "BT-Haptics-五项反馈修复Spec.html",
        ROOT / "BT-Haptics-五项反馈修复Spec.html",
        ROOT / "docs" / "BT-Haptics-五项反馈修复Spec.html",
    ]
    for path in candidates:
        if path.is_file():
            return path
    raise SystemExit(
        "Spec HTML not found; pass --spec <path to BT-Haptics-五项反馈修复Spec.html>"
    )


def build_hashes_from_files(final, version):
    root_exe = ROOT / "BT-Haptics.exe"
    candidate = final / f"local-{version}/player/BT-Haptics.exe"
    out = {}
    if root_exe.is_file():
        out["root_exe_sha256"] = sha256_file(root_exe)
    if candidate.is_file():
        out["candidate_sha256"] = sha256_file(candidate)
    engine = ROOT / "engine/target/release/bt-haptics-engine.exe"
    if engine.is_file():
        out["engine_release_sha256"] = sha256_file(engine)
    desktop = ROOT / "desktop/target/release/BT-Haptics.exe"
    if desktop.is_file():
        out["desktop_release_sha256"] = sha256_file(desktop)
    return out


def installation_errors(env, build, out, root_exe):
    if not env.get("install_root"):
        return []
    errors = []
    installed = build.get("root_exe_sha256")
    if (not isinstance(installed, str) or not root_exe.is_file()
            or sha256_file(root_exe).upper() != installed.upper()):
        errors.append("根目录 EXE 缺失或哈希不匹配")
    candidate = out / f"local-{env.get('version')}/player/BT-Haptics.exe"
    if (not candidate.is_file() or not isinstance(installed, str)
            or sha256_file(candidate).upper() != installed.upper()
            or str(build.get("candidate_sha256")).upper() != installed.upper()):
        errors.append("安装版本与候选 EXE 不匹配")
    previous = env.get("previous_root_exe_sha256")
    backup = out / "BT-Haptics.previous.exe"
    if "previous_root_exe_sha256" not in env or "root_backup" not in env:
        errors.append("缺少安装前记录")
    elif previous is None:
        if env["root_backup"] is not None or backup.exists():
            errors.append("无旧版本但存在备份")
    elif (env["root_backup"] != backup.name or not backup.is_file()
          or sha256_file(backup).upper() != str(previous).upper()):
        errors.append("旧版 EXE 备份缺失或哈希不匹配")
    if env.get("rollback_requested"):
        errors.append("该次安装已请求回滚")
    return errors


def validate_commands(entry, results_dir, expected_build, build_errors):
    """Return (status, reasons, commands) where status is ok/unverified/failed."""
    commands = entry.get("commands")
    assertions = entry.get("assertions")
    reasons = []
    if not isinstance(commands, list) or not commands:
        if isinstance(assertions, list) and any(isinstance(a, dict) and a.get("passed") is False for a in assertions):
            return "failed", ["断言失败，且缺少命令结果"], []
        return "unverified", ["缺少命令结果"], []
    clean = []
    missing_fields = []
    nonzero = list(build_errors)
    log_failures = []
    for index, command in enumerate(commands):
        if not isinstance(command, dict):
            missing_fields.append(f"命令[{index}]不是对象")
            continue
        missing = []
        for field in ("command", "startedAt", "build"):
            if not isinstance(command.get(field), str) or not command[field].strip():
                missing.append(field)
        exit_code = command.get("exitCode")
        if not isinstance(exit_code, int) or isinstance(exit_code, bool):
            missing.append("exitCode")
        elif exit_code != 0:
            nonzero.append(f"命令[{index}]退出码 {exit_code}")
        if missing:
            missing_fields.append(f"命令[{index}]缺少字段 {','.join(missing)}")
        if expected_build and isinstance(command.get("build"), str) and command["build"].upper() != expected_build.upper():
            nonzero.append(f"命令[{index}]构建哈希不匹配 {command['build']}")
        log_file = command.get("logFile")
        log_text = ""
        if log_file is not None and not isinstance(log_file, str):
            missing_fields.append(f"命令[{index}]日志路径格式错误")
        elif log_file:
            path = pathlib.Path(log_file)
            if not path.is_absolute():
                path = results_dir / path
            if not path.is_file():
                missing_fields.append(f"命令[{index}]日志文件缺失 {log_file}")
            else:
                try:
                    log_text = path.read_text(encoding="utf-8", errors="replace")
                except OSError:
                    missing_fields.append(f"命令[{index}]日志无法读取")
        inline = ""
        for key in ("output", "logTail"):
            value = command.get(key)
            if isinstance(value, str):
                inline += "\n" + value
            elif value is not None:
                missing_fields.append(f"命令[{index}]{key} 格式错误")
        match = FAILURE_MARKERS.search(log_text + "\n" + inline)
        if match:
            line = match.group(0).strip()
            log_failures.append(f"命令[{index}]日志包含失败标记：{line}")
        if missing:
            continue
        clean.append({
            "command": command["command"],
            "exitCode": exit_code,
            "startedAt": command["startedAt"],
            "durationMs": command.get("durationMs"),
            "build": command["build"],
            "logFile": log_file,
        })
    if nonzero:
        reasons.extend(nonzero)
    if log_failures:
        reasons.extend(log_failures)
    if not isinstance(assertions, list) or not assertions:
        reasons.append("缺少必需断言")
    else:
        for index, assertion in enumerate(assertions):
            if not isinstance(assertion, dict) or not isinstance(assertion.get("name"), str) or not assertion["name"].strip():
                reasons.append(f"断言[{index}]缺少名称")
                continue
            if assertion.get("passed") is not True:
                detail = assertion.get("detail") or ""
                reasons.append(f"断言失败：{assertion['name']} {detail}".strip())
    if reasons:
        return "failed", reasons + missing_fields, clean
    if missing_fields:
        return "unverified", missing_fields, clean
    return "ok", [], clean


def evaluate_task(task_id, entry, results_dir, expected_build, build_errors):
    if entry is None:
        return {
            "state": "未开始", "status": "unverified",
            "reason": "未验证：缺少结果文件输入", "commands": [], "assertions": [],
            "measured": [], "actual": "", "gap": "",
        }
    if not isinstance(entry, dict):
        return {
            "state": "未开始", "status": "unverified",
            "reason": "未验证：结果条目格式错误", "commands": [], "assertions": [],
            "measured": [], "actual": "", "gap": "",
        }
    state = entry.get("state")
    actual = entry.get("actual") if isinstance(entry.get("actual"), str) else ""
    gap = entry.get("gap") if isinstance(entry.get("gap"), str) else ""
    measured = entry.get("measured") if isinstance(entry.get("measured"), list) else []
    assertions = entry.get("assertions") if isinstance(entry.get("assertions"), list) else []
    commands = entry.get("commands") if isinstance(entry.get("commands"), list) else []
    if state is None:
        state = "离线通过" if (commands or assertions) else "未开始"
    elif state not in ALLOWED_STATES:
        state = "未开始"
    if state == "需返工" and not commands:
        return {
            "state": state, "status": "failed", "reason": "原始结果标为需返工",
            "commands": [], "assertions": assertions, "measured": measured,
            "actual": actual, "gap": gap,
        }
    if not commands and not assertions:
        if state in MANUAL_STATES:
            return {
                "state": state, "status": "manual", "reason": "",
                "commands": [], "assertions": [], "measured": measured,
                "actual": actual, "gap": gap,
            }
        return {
            "state": "未开始", "status": "unverified",
            "reason": "未验证：缺少命令结果", "commands": [], "assertions": [],
            "measured": measured, "actual": actual, "gap": gap,
        }
    outcome, reasons, clean = validate_commands(entry, results_dir, expected_build, build_errors)
    if state == "需返工":
        outcome = "failed"
        reasons.insert(0, "原始结果标为需返工")
    if outcome == "unverified":
        return {
            "state": "未开始", "status": "unverified",
            "reason": "未验证：" + "；".join(reasons), "commands": clean,
            "assertions": assertions, "measured": measured, "actual": actual, "gap": gap,
        }
    if outcome == "failed":
        return {
            "state": "需返工", "status": "failed",
            "reason": "；".join(reasons), "commands": clean,
            "assertions": assertions, "measured": measured, "actual": actual, "gap": gap,
        }
    return {
        "state": state, "status": "offline-pass" if state == "离线通过" else "manual", "reason": "",
        "commands": clean, "assertions": assertions, "measured": measured,
        "actual": actual, "gap": gap,
    }


def main(argv=None):
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="replace")
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--results", required=True, type=pathlib.Path)
    parser.add_argument("--final", type=pathlib.Path)
    parser.add_argument("--spec", type=pathlib.Path)
    parser.add_argument("--base", type=pathlib.Path, default=ROOT / "artifacts/feedback")
    args = parser.parse_args(argv)
    results_path = args.results.resolve()
    results = json.loads(results_path.read_text(encoding="utf-8"))
    if results.get("schema") != RUN_SCHEMA:
        raise SystemExit(f"unexpected results schema: {results.get('schema')!r}")
    run_id = str(results.get("runId") or "").strip()
    if not re.fullmatch(r"[A-Za-z0-9._-]+", run_id):
        raise SystemExit("results.runId must contain only letters, digits, '.', '_' or '-'")
    build = results.get("build")
    if not isinstance(build, dict):
        raise SystemExit("results.build is required")
    # Legacy runs identify the installed launcher. Candidate-only runs need no root file.
    primary = "root_exe_sha256" if "root_exe_sha256" in build else "candidate_sha256"
    if not isinstance(build.get(primary), str) or not build[primary].strip():
        raise SystemExit(f"results.build.{primary} is required")
    expected_build = build[primary].strip().upper()
    base = args.base.resolve()
    final = args.final.resolve() if args.final else base / f"final-{run_id}"
    spec = args.spec.resolve() if args.spec else default_spec_path()
    rows = parse_spec_rows(spec)
    if not rows:
        raise SystemExit(f"no task rows found in spec: {spec}")
    environment = results.get("environment")
    if not isinstance(environment, dict):
        raise SystemExit("results.environment is required")
    version = environment.get("version") or re.search(
        r'^version = "([^"]+)"', (ROOT / "desktop/Cargo.toml").read_text(encoding="utf-8"), re.M)[1]
    file_hashes = build_hashes_from_files(final, version)
    build_errors = []
    if primary == "candidate_sha256" and primary not in file_hashes:
        build_errors.append("候选 EXE 缺失")
    build_errors.extend(installation_errors(environment, build, final, ROOT / "BT-Haptics.exe"))
    for key in ("root_exe_sha256", "candidate_sha256", "desktop_release_sha256", "engine_release_sha256"):
        if key not in build:
            continue
        declared = build[key]
        if not isinstance(declared, str) or not re.fullmatch(r"[0-9a-fA-F]{64}", declared):
            build_errors.append(f"{key} 哈希格式错误")
            continue
        if key != "engine_release_sha256" and declared.upper() != expected_build:
            build_errors.append(f"{key} 与构建哈希不匹配")
        if key in file_hashes and declared.upper() != file_hashes[key].upper():
            build_errors.append(f"{key} 实际哈希与结果文件不一致")
    # Refuse to overwrite a previous evidence run.
    for marker in ("environment.json", "runs.json", "BT-Haptics-spec-progress.json"):
        if (final / marker).exists():
            raise SystemExit(f"refusing to overwrite existing evidence run: {final / marker}")
    for row in rows:
        if (base / row["id"] / run_id).exists():
            raise SystemExit(f"refusing to overwrite existing task run: {base / row['id'] / run_id}")
    final.mkdir(parents=True, exist_ok=True)
    environment = {**environment, "build": build, "verifiedFileHashes": file_hashes}
    dump(final / "environment.json", environment)
    dump(final / "settings-redacted.json", SETTINGS)
    synthetic = "\n".join(json.dumps(x, ensure_ascii=False) for x in TRACE) + "\n"
    if not (final / "trace.synthetic.ndjson").exists():
        (final / "trace.synthetic.ndjson").write_text(synthetic, encoding="utf-8")
    results_tasks = results.get("tasks")
    if not isinstance(results_tasks, dict):
        raise SystemExit("results.tasks must be an object")
    def reference(path):
        for parent in (ROOT, base, final):
            if path.is_relative_to(parent) and parent.parent != parent:
                return path.relative_to(parent).as_posix()
        return path.name

    rel_final = reference(final)
    evaluated = {}
    tasks_output = []
    runs_tasks = {}
    for row in rows:
        task_id = row["id"]
        result = evaluate_task(task_id, results_tasks.get(task_id), results_path.parent, expected_build, build_errors)
        evaluated[task_id] = result
        d = base / task_id / run_id
        d.mkdir(parents=True, exist_ok=False)
        task_env = {**environment, "task": task_id}
        dump(d / "environment.json", task_env)
        dump(d / "settings-redacted.json", SETTINGS)
        entry = results_tasks.get(task_id) if isinstance(results_tasks.get(task_id), dict) else {}
        trace = entry.get("trace") if isinstance(entry.get("trace"), list) else None
        if trace:
            trace_lines = [json.dumps({"task": task_id, **x}, ensure_ascii=False) for x in trace]
        elif result["measured"]:
            trace_lines = [
                json.dumps({"task": task_id, "kind": "measured", "source": "results.json", "line": line}, ensure_ascii=False)
                for line in result["measured"]
            ]
        elif task_id == "G03":
            trace_lines = [
                json.dumps({"task": task_id, **x}, ensure_ascii=False) for x in TRACE
            ]
        else:
            trace_lines = [json.dumps({"task": task_id, "kind": "unavailable",
                                       "reason": result["reason"] or "no measured trace captured; see expected-vs-actual.md and test.log"}, ensure_ascii=False)]
        (d / "trace.ndjson").write_text("\n".join(trace_lines) + "\n", encoding="utf-8")
        status_label = result["state"]
        if result["status"] == "unverified":
            status_label = f"未验证（{result['state']}）"
        note_parts = []
        if result["reason"]:
            note_parts.append(result["reason"])
        if result["actual"] and result["status"] not in ("failed", "unverified"):
            note_parts.append(result["actual"])
        if result["gap"]:
            note_parts.append(f"残余/缺口：{result['gap']}")
        (d / "expected-vs-actual.md").write_text(
            f"# {task_id} · 预期与实际\n\n- 状态：{status_label}\n"
            + (f"- 判定说明：{result['reason']}\n" if result["reason"] else "")
            + f"- 原始记录：{result['actual'] or '（无）'}\n- 残余/缺口：{result['gap'] or '（无）'}\n"
            f"- 原始结果：`{reference(results_path)}`\n- 最终记录：`{rel_final}/test.log`\n"
            f"- 构建标识：player `{expected_build}` / engine `{build.get('engine_release_sha256')}`\n",
            encoding="utf-8",
        )
        command_text = "\n".join(
            f"- `{c['command']}` -> exit {c['exitCode']} (build {c['build']}, started {c['startedAt']})"
            for c in result["commands"]
        ) or "- 未运行（缺少真机/游戏/资料证据或未提供结果）"
        assertion_text = "\n".join(
            f"- [{'PASS' if a.get('passed') is True else 'FAIL'}] {a.get('name', '?')}: {a.get('detail', '')}"
            for a in result["assertions"] if isinstance(a, dict)
        ) or "(none)"
        (d / "test.log").write_text(
            f"{task_id} state={result['state']} status={result['status']}\n"
            + (f"reason={result['reason']}\n" if result["reason"] else "")
            + f"build={expected_build}\ncommands:\n{command_text}\n"
            f"assertions:\n{assertion_text}\nmeasured:\n"
            + ("\n".join(result["measured"]) or "(none)")
            + f"\n{result['actual']}\n{result['gap']}\n",
            encoding="utf-8",
        )
        tasks_output.append({
            **row, "state": result["state"],
            "note": " ".join(note_parts).strip(),
        })
        runs_tasks[task_id] = {
            "state": result["state"],
            "status": result["status"],
            "reason": result["reason"],
            "commands": result["commands"],
            "assertions": result["assertions"],
            "build": expected_build,
            "log": f"{rel_final}/test.log",
            "results": reference(results_path),
            "expectedVsActual": reference(d / "expected-vs-actual.md"),
            "measured": result["measured"],
        }
    output = {
        "spec": "bt-five-spec-20261227-v1", "baseline": "c78dded", "headAtReview": environment.get("review_baseline", {}).get("reviewed_head"),
        "exported": results.get("generatedAt") or results.get("exported") or "",
        "tasks": tasks_output,
    }
    acceptance = base / "acceptance"
    dump(acceptance / "BT-Haptics-spec-progress.json", output)
    dump(final / "BT-Haptics-spec-progress.json", output)
    runs = {
        "schema": RUN_SCHEMA,
        "runId": run_id,
        "generatedAt": results.get("generatedAt"),
        "build": build,
        "verifiedFileHashes": file_hashes,
        "rawLog": f"{rel_final}/test.log",
        "results": reference(results_path),
        "tasks": runs_tasks,
    }
    dump(acceptance / "runs.json", runs)
    dump(final / "runs.json", runs)
    counts = {}
    for result in evaluated.values():
        counts[result["state"]] = counts.get(result["state"], 0) + 1
    print(f"wrote {len(rows)} task dirs for run {run_id}; states={counts}")


if __name__ == "__main__":
    main()
