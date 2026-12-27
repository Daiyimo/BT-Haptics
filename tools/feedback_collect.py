# SPDX-License-Identifier: GPL-3.0-only
"""Run offline verification commands and record actual results for evidence.

Usage:
  python tools/feedback_collect.py --run-id 20261227-153000 \
      [--out artifacts/feedback/final-20261227-153000] \
      [--libviiper .tools/libviiper-out/libVIIPER.dll] \
      [--vendor PATH] [--reviewed-head COMMIT]

By default only build the candidate. --install-root explicitly confirms
replacement of BT-Haptics.exe after backing it up in the run directory.
Failed verification restores the previous launcher. Without --vendor the
collector uses bundled sources or runs cargo vendor --locked.

The generated results.json follows bt-feedback-results-v1 and records each
command, actual exit code, start time, duration, build hash and captured log.
It never sets pass/fail state by hand: tools/feedback_evidence.py validates
these results and derives the acceptance states.
"""
import argparse
import datetime
import hashlib
import json
import os
import pathlib
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time

from feedback_evidence import evaluate_task, installation_errors

ROOT = pathlib.Path(__file__).resolve().parents[1]
TOOL_VERSION = re.search(r'^version = "([^"]+)"', (ROOT / "desktop/Cargo.toml").read_text(encoding="utf-8"), re.M)[1]
CARGO = str(pathlib.Path.home() / ".cargo" / "bin" / "cargo.exe")
if not pathlib.Path(CARGO).is_file():
    CARGO = "cargo"
ZELDA_PROFILE = {
    "closeAction": "ask", "audioResponse": "rhythm", "gamePreset": "zelda-totk",
    "adaptiveGripCurve": "soft", "adaptiveShoulderEcho": False, "adaptiveTriggers": True,
    "adaptiveResistance": False,
    "shoulder": False, "shoulderGain": 0, "shoulderThreshold": 5,
    "grip": True, "audioGrip": True, "gripGain": 38, "gripThreshold": 8,
    "trigger": True, "kick": 14, "base": 0, "start": 4, "frequency": 24,
    "sensitivity": 100, "triggerThreshold": 16, "triggerPress": False, "shoulderPress": False,
    "triggers": {
        "left": {"strength": 12, "base": 0, "start": 4, "frequency": 24, "travel": 9, "followShared": False},
        "right": {"strength": 14, "base": 0, "start": 4, "frequency": 24, "travel": 9, "followShared": False},
    },
    "channels": None, "dialogueStrength": 0, "bgm": False,
    "voiceFilter": "balanced", "impactProtection": True, "focusEffects": True,
    "harmonicSuppression": True,
}


def sha256_file(path):
    return hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest().upper()


def utc_now():
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def find_env():
    env = os.environ.copy()
    cargo_bin = str(pathlib.Path.home() / ".cargo" / "bin")
    env["PATH"] = cargo_bin + os.pathsep + env.get("PATH", "")
    env["PYTHONUTF8"] = "1"
    return env


def redact(text):
    text = text.replace("\r\n", "\n")
    for path, label in ((ROOT, "<repo>"), (pathlib.Path.home(), "<home>")):
        for form in {str(path), path.as_posix(), str(path).replace("\\", "\\\\")}:
            text = re.sub(re.escape(form), label, text, flags=re.I)
    # Format-Table may truncate a path inside the checkout or user name.
    text = re.sub(r"(?im)[a-z]:[\\/][^\r\n]*…(?=\r*$)", "<path>", text)
    return re.sub(r"(?i)[a-z]:[\\/]+users[\\/]+[^\\/\r\n]+", "<home>", text)


def installation_record(root_exe, install):
    previous = sha256_file(root_exe) if root_exe.is_file() else None
    return {
        "install_root": install,
        "previous_root_exe_sha256": previous,
        "root_backup": "BT-Haptics.previous.exe" if install and previous else None,
    }


def publish(rec, dll, root_exe, install=False):
    record = installation_record(root_exe, install)
    args = ["pwsh", "-NoProfile", "-File", "tools/publish-local.ps1",
            "-ViiperDll", str(dll), "-OutputRoot", str(rec.out)]
    if install:
        if record["root_backup"]:
            backup = rec.out / record["root_backup"]
            with root_exe.open("rb") as src, backup.open("xb") as dst:
                shutil.copyfileobj(src, dst)
            if sha256_file(backup) != record["previous_root_exe_sha256"]:
                raise SystemExit("root backup mismatch")
        rec.installation = record
        args.append("-InstallRoot")
    code, _ = rec.run("publish-local", subprocess.list2cmdline(args), args, timeout=1800)
    return code, record


def rollback_install(out, root_exe, record):
    previous = record["previous_root_exe_sha256"]
    current = sha256_file(root_exe) if root_exe.is_file() else None
    if current == previous:
        return
    candidate = out / f"local-{TOOL_VERSION}/player/BT-Haptics.exe"
    if current and (not candidate.is_file() or current != sha256_file(candidate)):
        raise RuntimeError("root launcher changed independently; backup retained")
    if previous is None:
        root_exe.unlink()
        return
    backup = out / record["root_backup"]
    with tempfile.NamedTemporaryFile(dir=root_exe.parent, delete=False) as temp:
        stage = pathlib.Path(temp.name)
    try:
        shutil.copyfile(backup, stage)
        if sha256_file(stage) != previous:
            raise RuntimeError("refusing to restore damaged backup")
        os.replace(stage, root_exe)
    finally:
        stage.unlink(missing_ok=True)


def derive_states(tasks, out, build, errors):
    failed = []
    for key, task in tasks.items():
        if "commands" not in task and "assertions" not in task:
            continue
        result = evaluate_task(key, task, out, build, errors)
        task["state"] = result["state"]
        if result["status"] in ("failed", "unverified"):
            failed.append(key)
            task["actual"] = result["reason"]
    return failed


class Recorder:
    def __init__(self, out):
        self.out = out
        self.logs = out / "logs"
        self.logs.mkdir(parents=True, exist_ok=True)
        self.raw_path = out / "test.log"
        self.records = {}
        self.texts = {}
        self.raw = []
        self.env = find_env()
        self.build = None
        self.installation = None

    def run(self, key, display, argv, cwd=ROOT, timeout=900):
        started = utc_now()
        t0 = time.perf_counter()
        try:
            proc = subprocess.run(argv, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                  timeout=timeout, env=self.env)
            code = proc.returncode
            text = proc.stdout.decode("utf-8", errors="replace")
        except subprocess.TimeoutExpired as error:
            code = 124
            raw = error.stdout or b""
            text = raw.decode("utf-8", errors="replace") + f"\nTIMEOUT after {timeout}s\n"
        except OSError as error:
            code = 127
            text = f"launch failed: {error}\n"
        text, display = redact(text), redact(display)
        duration_ms = round((time.perf_counter() - t0) * 1000)
        log_rel = f"logs/{key}.log"
        (self.logs / f"{key}.log").write_text(text, encoding="utf-8")
        record = {
            "command": display, "exitCode": code, "startedAt": started,
            "durationMs": duration_ms, "logFile": log_rel,
        }
        if self.build:
            record["build"] = self.build
        self.records[key] = record
        self.texts[key] = text
        self.raw.append(f"=== {display} ===\nexit={code} started={started} duration_ms={duration_ms}\n{text}\n")
        print(f"[{key}] exit={code} {duration_ms} ms", flush=True)
        return code, text

    def finish_raw(self):
        self.raw_path.write_text("\n".join(self.raw), encoding="utf-8")


def line_matching(text, prefix):
    for line in text.splitlines():
        if line.startswith(prefix):
            return line
    return None


def parse_e03(text):
    line = line_matching(text, "E03 ")
    if not line:
        return None
    out = {"line": line}
    for name in ("background", "recall", "peaks", "outside_ms"):
        match = re.search(rf"{name} P0=(\[[^\]]*\])(?:/max=([0-9.]+))? P3=(\[[^\]]*\])(?:/max=([0-9.]+))?", line)
        if match:
            out[name] = (match.group(1), match.group(2), match.group(3), match.group(4))
    return out


def main(argv=None):
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="replace")
    parser = argparse.ArgumentParser(allow_abbrev=False, description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--run-id", default=datetime.datetime.now().strftime("%Y%m%d-%H%M%S"))
    parser.add_argument("--out", type=pathlib.Path)
    parser.add_argument("--libviiper", type=pathlib.Path, default=ROOT / ".tools/libviiper-out/libVIIPER.dll")
    parser.add_argument("--vendor", type=pathlib.Path)
    parser.add_argument("--reviewed-head", help="commit reviewed before the fixes, separate from build HEAD")
    parser.add_argument("--install-root", action="store_true", help="confirm root launcher replacement with backup")
    args = parser.parse_args(argv)
    run_id = args.run_id
    if not re.fullmatch(r"[A-Za-z0-9._-]+", run_id):
        raise SystemExit("invalid run id")
    out = (args.out or ROOT / "artifacts/feedback" / f"final-{run_id}").resolve()
    if (out / "results.json").exists() or (out / "runs.json").exists():
        raise SystemExit(f"refusing to overwrite existing run directory: {out}")
    out.mkdir(parents=True, exist_ok=True)
    dll = args.libviiper.resolve()
    vendor = args.vendor.resolve() if args.vendor else ROOT / "engine/vendor"
    reviewed = None
    if args.reviewed_head:
        reviewed = subprocess.check_output(
            ["git", "rev-parse", "--verify", "--end-of-options", args.reviewed_head + "^{commit}"],
            cwd=ROOT, text=True).strip()
    if not dll.is_file():
        raise SystemExit(f"missing libVIIPER.dll: {dll}")
    if args.vendor and not vendor.is_dir():
        raise SystemExit(f"missing vendor directory: {vendor}")
    rec = Recorder(out)
    root_exe = ROOT / "BT-Haptics.exe"
    if not vendor.is_dir():
        vendor = out / "vendor"
        cmd = [CARGO, "vendor", "--locked", "--manifest-path", "engine/Cargo.toml",
               "--sync", "desktop/Cargo.toml", "--sync", "padlink/Cargo.toml", str(vendor)]
        if rec.run("vendor", subprocess.list2cmdline(cmd), cmd)[0]:
            rec.finish_raw()
            raise SystemExit("cargo vendor failed; supply --vendor for offline builds")
    try:
        collect(args, rec, dll, root_exe, vendor, reviewed)
    except BaseException:
        if rec.installation:
            rollback_install(out, root_exe, rec.installation)
            print("Root launcher restored to its previous state.", file=sys.stderr)
        raise


def collect(args, rec, dll, root_exe, vendor, reviewed):
    out, run_id = rec.out, args.run_id
    engine_exe = ROOT / "engine/target/release/bt-haptics-engine.exe"
    bridge_exe = out / f"local-{TOOL_VERSION}/bridge/KunpengBridge.Preview.exe"
    player_exe = out / f"local-{TOOL_VERSION}/player/BT-Haptics.exe"
    zelda_path = out / "zelda-profile.json"
    zelda_path.write_text(json.dumps(ZELDA_PROFILE, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    code, installation = publish(rec, dll, root_exe, args.install_root)
    if code != 0:
        rec.finish_raw()
        raise SystemExit("publish-local failed; see logs/publish-local.log")
    build = {
        "candidate_sha256": sha256_file(player_exe),
        "engine_release_sha256": sha256_file(engine_exe),
        "desktop_release_sha256": sha256_file(ROOT / "desktop/target/release/BT-Haptics.exe"),
    }
    if args.install_root:
        build["root_exe_sha256"] = sha256_file(root_exe)
        if build["root_exe_sha256"] != build["candidate_sha256"]:
            raise SystemExit("installed launcher mismatch")
    action = "已通过 --install-root 安装根目录 EXE" if args.install_root else "仅构建候选，未安装根目录 EXE"
    rec.build = build["candidate_sha256"]
    for record in rec.records.values():
        record["build"] = build["candidate_sha256"]

    # 2. Source and environment records.
    rec.run("git-head", "git rev-parse HEAD", ["git", "rev-parse", "HEAD"])
    rec.run("git-status", "git status --short", ["git", "status", "--short"])
    rec.run("git-diff", "git diff --stat c78dded -- engine/src third_party/libviiper src/BT-Haptics.Web/wwwroot",
            ["git", "diff", "--stat", "c78dded", "--", "engine/src", "third_party/libviiper", "src/BT-Haptics.Web/wwwroot"])

    rec.run("libviiper-diff", "git diff --exit-code --stat c78dded -- third_party/libviiper",
            ["git", "diff", "--exit-code", "--stat", "c78dded", "--", "third_party/libviiper"])
    rec.run("git-branch", "git branch --show-current", ["git", "branch", "--show-current"])
    for tool, binary in (("rustc", "rustc"), ("cargo", CARGO), ("node", "node")):
        rec.run(tool, f"{tool} --version", [binary, "--version"])

    # 3. Format, clippy and tests for all three Rust projects.
    for project in ("engine", "padlink", "desktop"):
        rec.run(f"fmt-{project}", f"cargo fmt --manifest-path {project}/Cargo.toml -- --check",
                [CARGO, "fmt", "--manifest-path", f"{project}/Cargo.toml", "--", "--check"])
        rec.run(f"clippy-{project}", f"cargo clippy --locked --manifest-path {project}/Cargo.toml --all-targets -- -D warnings",
                [CARGO, "clippy", "--locked", "--manifest-path", f"{project}/Cargo.toml", "--all-targets", "--", "-D", "warnings"], timeout=1200)
        rec.run(f"test-{project}", f"cargo test --locked --manifest-path {project}/Cargo.toml",
                [CARGO, "test", "--locked", "--manifest-path", f"{project}/Cargo.toml"], timeout=1200)
    rec.run("test-desktop-full", "cargo test --locked --manifest-path desktop/Cargo.toml --features full",
            [CARGO, "test", "--locked", "--manifest-path", "desktop/Cargo.toml", "--features", "full"], timeout=1200)
    rec.run("test-desktop-lab", "cargo test --locked --manifest-path desktop/Cargo.toml --features lab",
            [CARGO, "test", "--locked", "--manifest-path", "desktop/Cargo.toml", "--features", "lab"], timeout=1200)
    rec.run("test-web", "node --test tests/web/*.test.mjs",
            ["node", "--test", *[str(p) for p in sorted(ROOT.glob("tests/web/*.test.mjs"))]], timeout=300)
    rec.run("test-source-pack", "python tests/test_source_pack.py", ["python", "-X", "utf8", "tests/test_source_pack.py"])
    rec.run("test-feedback-evidence", "python -X utf8 -m unittest tests.test_feedback_evidence -v",
            ["python", "-X", "utf8", "-m", "unittest", "tests.test_feedback_evidence", "-v"])
    rec.run("e03", "cargo test --locked --manifest-path engine/Cargo.toml win::rhythm_worker::tests::music_rejection_keeps_impacts -- --nocapture",
            [CARGO, "test", "--locked", "--manifest-path", "engine/Cargo.toml",
             "win::rhythm_worker::tests::music_rejection_keeps_impacts", "--", "--nocapture"], timeout=600)

    # 4. Loopback, bridge output and replay checks.
    rec.run("usbip", f"python tests/usbip_loopback.py engine/target/release/bt-haptics-engine.exe {dll.as_posix()}",
            ["python", "-X", "utf8", "tests/usbip_loopback.py", "engine/target/release/bt-haptics-engine.exe", str(dll)], timeout=600)
    rec.run("bridge-output", f"pwsh -NoProfile -File tools/test-bridge-output.ps1 -Preview {bridge_exe.as_posix()} -Engine engine/target/release/bt-haptics-engine.exe",
            ["pwsh", "-NoProfile", "-File", "tools/test-bridge-output.ps1", "-Preview", str(bridge_exe), "-Engine", str(engine_exe)], timeout=300)
    rec.run("kp40e-default", "python tools/kp40e_replay.py --live",
            ["python", "-X", "utf8", "tools/kp40e_replay.py", "--live"], timeout=300)
    rec.run("kp40e-background", "python tools/kp40e_replay.py --background --live",
            ["python", "-X", "utf8", "tools/kp40e_replay.py", "--background", "--live"], timeout=300)
    rec.run("kp40e-zelda-background", f"python tools/kp40e_replay.py --profile {zelda_path.as_posix()} --background --live",
            ["python", "-X", "utf8", "tools/kp40e_replay.py", "--profile", str(zelda_path), "--background", "--live"], timeout=300)

    # 5. Export full source and rebuild it cleanly outside the workspace.
    source_dir = out / "source-check"
    (source_dir / "out").mkdir(parents=True, exist_ok=True)
    (source_dir / "player").mkdir(parents=True, exist_ok=True)
    zip_path = source_dir / "out" / f"BT-Haptics-{TOOL_VERSION}-full-source.zip"
    rec.run("source-export", f"python tools/bridge_source.py {zip_path.as_posix()} --vendor {vendor.as_posix()}",
            ["python", "-X", "utf8", "tools/bridge_source.py", str(zip_path), "--vendor", str(vendor)], timeout=600)
    clean_ok = False
    if zip_path.is_file():
        with tempfile.TemporaryDirectory(prefix="bt-full-src-") as temp:
            extract = pathlib.Path(temp)
            shutil.unpack_archive(str(zip_path), str(extract))
            clean_code, _ = rec.run(
                "source-clean-build",
                f"pwsh -NoProfile -File tools/publish-local.ps1 -ViiperDll {dll} -OutputRoot <extract>/artifacts/feedback-clean",
                ["pwsh", "-NoProfile", "-File", "tools/publish-local.ps1", "-ViiperDll", str(dll),
                 "-OutputRoot", str(extract / "artifacts/feedback-clean")],
                cwd=extract, timeout=1800,
            )
            extracted_exe = extract / f"artifacts/feedback-clean/local-{TOOL_VERSION}/player/BT-Haptics.exe"
            if clean_code == 0 and extracted_exe.is_file():
                extracted_hash = sha256_file(extracted_exe)
                shutil.copy2(extracted_exe, source_dir / "player" / "BT-Haptics.exe")
                (source_dir / "source-build.txt").write_text(
                    f"extracted-source build BT-Haptics.exe sha256={extracted_hash}\n", encoding="utf-8")
                rec.texts["source-clean-build"] += f"\nextracted-source build BT-Haptics.exe sha256={extracted_hash}\n"
                (rec.logs / "source-clean-build.log").write_text(rec.texts["source-clean-build"], encoding="utf-8")
                clean_ok = extracted_hash == build["candidate_sha256"]
    else:
        rec.run("source-clean-build", "source export missing", ["python", "-c", "raise SystemExit(1)"], timeout=30)
    rec.finish_raw()

    def log(key):
        return rec.texts.get(key, "")

    def ok(key):
        return rec.records.get(key, {}).get("exitCode") == 0

    def assertion(name, passed, detail=""):
        return {"name": name, "passed": bool(passed), "detail": detail}

    def contains(key, needle, name=None):
        text = log(key)
        passed = needle in text
        return assertion(name or f"{key} 包含 {needle[:48]}", passed, "" if passed else f"未找到：{needle[:80]}")

    def regex(key, pattern, name, detail=""):
        match = re.search(pattern, log(key))
        return assertion(name, match is not None, detail or (match.group(0) if match else f"未匹配 {pattern}"))

    def exit_ok(key, name=None):
        return assertion(name or f"{key} 退出码为 0", ok(key), f"exit={rec.records.get(key, {}).get('exitCode')}")

    def command(*keys):
        return [rec.records[k] for k in keys if k in rec.records]

    def fmt_clippy_tests(project):
        return [
            exit_ok(f"fmt-{project}"), exit_ok(f"clippy-{project}"), exit_ok(f"test-{project}"),
            regex(f"test-{project}", r"test result: ok\. \d+ passed; 0 failed", f"{project} 测试全部通过"),
        ]

    e03 = parse_e03(log("e03"))
    e03_assertions = []
    if e03 and all(k in e03 for k in ("background", "recall", "peaks", "outside_ms")):
        bg = e03["background"]
        recall = e03["recall"]
        peaks = e03["peaks"]
        outside = e03["outside_ms"]
        # Parse max values without eval: regex captured max strings or list strings.
        bg_max_p0 = float(bg[1] or 0)
        bg_max_p3 = float(bg[3] or 0)
        rec_max_p3 = float(recall[3] or 0)
        out_p0 = float(outside[1] or 0)
        out_p3 = float(outside[3] or 0)
        e03_assertions += [
            assertion("E03 背景帧最大事件 P3 显著低于 P0", bg_max_p3 * 10 <= bg_max_p0 * 3, f"P0={bg_max_p0} P3={bg_max_p3}"),
            assertion("E03 召回帧最大 >= 5", rec_max_p3 >= 5, f"P3 recall max={rec_max_p3}"),
            assertion("E03 标注窗外非零时长 P3 <= 30% P0", out_p3 <= out_p0 * 0.3, f"P0={out_p0}ms P3={out_p3}ms"),
            assertion("E03 冲击峰值不变", peaks[0] == peaks[2], f"P0={peaks[0]} P3={peaks[2]}"),
            assertion("E03 测试通过（含离线与实时一致断言）",
                      "win::rhythm_worker::tests::music_rejection_keeps_impacts ... ok" in log("e03"),
                      "music_rejection_keeps_impacts 内 assert_eq!(off3, live3)"),
        ]
    else:
        e03_assertions.append(assertion("E03 指标行可解析", False, "缺少 E03 指标输出"))

    usbip_bench = [line for line in log("usbip").splitlines() if line.startswith("INPUT_BENCH ")]
    usbip_assertions = [
        exit_ok("usbip"),
        contains("usbip", "PASS: IPv4 loopback only", "usbip 回环全部通过"),
        assertion("C06 基线与负载均无丢键", len(usbip_bench) == 2 and all("lost=0" in line for line in usbip_bench), "; ".join(usbip_bench)),
    ]
    kp40e_assertions = []
    for key in ("kp40e-default", "kp40e-background", "kp40e-zelda-background"):
        kp40e_assertions += [
            exit_ok(key),
            contains(key, "PASS: KP40E desktop-encoded settings (1552 bytes)", f"{key} 1552 字节设置与通道隔离"),
            contains(key, "live-vs-offline max diff=0", f"{key} 离线/实时最大差为 0"),
        ]
    clean_assertions = [
        exit_ok("source-export"),
        exit_ok("source-clean-build"),
        contains("source-clean-build", f"extracted-source build BT-Haptics.exe sha256={build['candidate_sha256']}",
                 "解包源码干净重建 EXE 哈希与候选一致"),
    ]
    if not clean_ok:
        clean_assertions.append(assertion("解包重建哈希匹配", False, "解包重建未完成或哈希不一致"))

    env = {
        "task": "G01", "date": datetime.date.today().isoformat(), "workspace": ROOT.name, "branch": log("git-branch").strip(),
        "head": line_matching(log("git-head"), "") or "",
        "review_baseline": {"reviewed_head": reviewed, "baseline": "c78dded"},
        "version": TOOL_VERSION, **installation,
        "worktree": log("git-status").strip(),
        "os": platform.platform(),
        "toolchain": {**{key: log(key).strip() for key in ("rustc","cargo","node")}, "python": platform.python_version()},
        "device": {"pid": None, "model": None, "firmware": None, "connection": None, "count": None, "mapping_software": None},
        "game": {"title": None, "store": None, "version": None, "steam_input": None},
        "real_device_tested": False, "audio_captured": False, "global_input_captured": False,
    }
    if not env["head"].strip():
        env["head"] = log("git-head").strip()

    tests = {
        "G01": {
            "commands": command("git-head", "git-status", "publish-local"),
            "assertions": [exit_ok("git-head"), exit_ok("git-status"), exit_ok("publish-local"),
                           assertion("候选与桌面构建一致", rec.build == build["desktop_release_sha256"])],
            "actual": f"已记录 HEAD、工作树、构建哈希、时间与工具链版本。{action}。",
            "gap": "未执行真实手柄或游戏测试，相关字段按规格写 null。",
        },
        "G02": {
            "commands": command("git-diff", "libviiper-diff"),
            "assertions": [exit_ok("git-diff"), exit_ok("libviiper-diff", "libviiper 与基准无差异")],
            "actual": "已记录 engine/src、wwwroot 和 third_party/libviiper 相对 c78dded 的差异统计，单独检查 libviiper 是否有变化。",
            "gap": "差异统计无法证明宿主与桥接职责划分或硬件等价性。",
        },
        "G03": {
            "commands": command("test-desktop", "test-desktop-full", "test-desktop-lab", "test-web", "test-feedback-evidence"),
            "assertions": fmt_clippy_tests("desktop") + [
                exit_ok("test-desktop-full"), exit_ok("test-desktop-lab"),
                contains("test-desktop", "session::tests::diagnostics_deduplicate_input_summary_and_split_input_edges ... ok"),
                contains("test-desktop", "session::tests::diagnostics_count_frames_once_across_edges_and_summaries ... ok"),
                contains("test-desktop", "session::tests::diagnostics_separate_zero_writes_failures_and_software_loopback ... ok"),
                regex("test-web", r"ℹ fail 0", "Web 测试无失败"),
            ],
            "actual": "分层诊断保持按需开启（默认关闭，内存聚合，无高频同步写盘）；零速率/零反馈快照/软件回环就绪不再误计成功；INPUT_EDGE、INPUT_RATE 与 INPUT_DIAG 同批按帧数去重；INPUT_EDGE 区分原始边沿、映射边沿与提交结果，帧号跨秒单调；UI 未观测层仍显示待确认。",
            "gap": "真实会话长时间诊断体积与磁盘行为未验证（默认关闭）。",
        },
        "G04": {
            "commands": command("test-desktop"),
            "assertions": [
                contains("test-desktop", "http::tests::backup_errors_and_request_types_map_to_expected_status ... ok"),
                contains("test-desktop", "session::tests::save_with_session_requires_matching_running_audio_session ... ok"),
                contains("test-desktop", "config::tests::backup_and_recovery_preserve_both_generations ... ok"),
            ],
            "actual": "HTTP 428/412/400/404 与 sessionId 校验、写盘后身份复核、备份往返与脱敏由测试覆盖。",
            "gap": "未在真实 DS 断线/重连硬件上演练。",
        },
        "A01": {
            "commands": command("test-desktop"),
            "assertions": [contains("test-desktop", "hardware::discovery::tests::kp20_route_matrix ... ok")],
            "actual": "discovery.rs Scan 分类与 kp20_route_matrix 覆盖标准输入、厂商控制集合、同 PID 两台、控制占用、错误长度、共享产品串、残留接收器槽位。",
            "gap": "未在真实 KP20/20 精英上验证。",
        },
        "A02": {
            "commands": command("test-desktop", "test-web"),
            "assertions": [
                contains("test-desktop", "config::tests::grip_compatible_switch_creates_full_recovery_point ... ok"),
                regex("test-web", r"ℹ fail 0", "Web 测试无失败"),
            ],
            "actual": "布局偏移、outputIssue 原因提示、恢复音频握把按钮与 grip_compatible 冲突清除/恢复点逻辑保持并通过回归。",
            "gap": "四路组合报文固件支持仍待实机。",
        },
        "A03": {
            "commands": command("test-engine"),
            "assertions": fmt_clippy_tests("engine") + [
                contains("test-engine", "rhythm_stage_sequence_and_reason_codes ... ok"),
            ],
            "actual": "rhythm_stage_sequence_and_reason_codes 验证 48 kHz 左右/双侧/静音序列、结束后归零与 D6 原因码。",
            "gap": "未跑真实 48 kHz 采集与实体马达。",
        },
        "A04": {
            "commands": command("test-engine"),
            "assertions": [
                contains("test-engine", "win::native::tests::rumble_owners_and_clear ... ok"),
                contains("test-engine", "win::native::tests::pulse_cutoff_boundary_and_gap_evidence ... ok"),
            ],
            "actual": "Rumble 归属、650 ms 原生连续脉冲边界与短空隙证据由 native 测试覆盖。",
            "gap": "仅验证当前编码，不证明固件行为。",
        },
        "A05": {
            "commands": command("test-desktop", "test-engine", "test-padlink"),
            "assertions": [
                contains("test-desktop", "production_unique_uses_online_state_and_identity_intersection ... ok"),
                contains("test-engine", "win::xinput::tests::stale_slot_is_ignored_and_identity_is_rechecked_before_write ... ok"),
                contains("test-padlink", "input::unique_slot_uses_online_state_and_identity_intersection ... ok"),
            ],
            "actual": "桌面/引擎/桥接选槽统一为 XInputGetState 在线 ∩ VID/PID 身份；离线旧槽不遮挡在线手柄，两槽在线拒绝歧义，写前重验身份。",
            "gap": "未连接真实双同 PID 手柄；同型号同槽位热替换序列号无法单独识别。",
        },
        "A06": {
            "commands": command("test-desktop"),
            "assertions": [
                contains("test-desktop", "config::tests::grip_compatible_switch_creates_full_recovery_point ... ok"),
                contains("test-desktop", "config::tests::grip_switch_failure_preserves_existing_recovery_point ... ok"),
                contains("test-desktop", "session::tests::grip_switch_stops_only_the_observed_session ... ok"),
                contains("test-desktop", "session::tests::grip_switch_rejects_unconfirmed_clear ... ok"),
            ],
            "actual": "兼容切换幂等、恢复点完整；主文件写入失败时保留旧恢复点（事务式提交/回滚）；prepare_grip_switch 仅停止观察到的同一 sessionId，且必须确认手柄退振/释放扳机进入 stopped，否则报错并保留原配置。",
            "gap": "HTTP 路由成功停止路径依赖真实 XInput 唯一槽校验，未在真机点按。",
        },
        "A07": {"state": "待真机", "actual": "未执行：需要真实 KP20/KP20 精英（5126/5128/5190/5191 等）分连接方式测试 2/3/4/5、双握把连续与四路节奏手感。", "gap": "缺少真实硬件与观察者确认；不得用其他型号代替。"},
        "A08": {"state": "受限交付", "actual": "docs/compatibility.md 与 docs/getting-started.md 区分检测到接口、已发命令和玩家确认，并说明双握把兼容模式、脉冲预算及调度限制、非阻塞语音推理和诊断计数。", "gap": "20 标准与精英的实机签收矩阵待真机。"},
        "B01": {"state": "缺资料", "actual": "未取得玩家所指菜单的画面、游戏版本、键位图与 Steam Input 设置；已按标题页/系统菜单/详情/按键提示分类记录缺口，未提交全局换键补丁。", "gap": "需要玩家提供游戏内键位截图/版本。"},
        "B02": {
            "commands": command("test-padlink"),
            "assertions": [contains("test-padlink", "input::menu_and_faces_roundtrip ... ok")],
            "actual": "menu_and_faces_roundtrip 黄金向量覆盖 Start/Back/ABXY/触摸/摇杆阈值/扳机/释放与中性帧。",
            "gap": "未验证真实游戏消费。",
        },
        "B03": {
            "commands": command("usbip", "test-desktop"),
            "assertions": usbip_assertions + [
                contains("test-desktop", "session::tests::diagnostics_deduplicate_input_summary_and_split_input_edges ... ok"),
                contains("test-desktop", "session::tests::diagnostics_count_frames_once_across_edges_and_summaries ... ok"),
            ],
            "measured": [line for line in log("usbip").splitlines() if line.startswith("PASS: IPv4 loopback")],
            "actual": "usbip_loopback.py 锁定 ASB14 读回虚拟 HID 按键与触摸并覆盖 B 向量；padlink 诊断输出单调帧号 raw/mapped/submitted 边沿与 INPUT_DIAG 累计序列，桌面去重并区分各层；gamepad-monitor.js 按选中设备与 mapping 显示。",
            "gap": "未启动游戏，游戏动作层只能由观察者确认。",
        },
        "B04": {"state": "缺资料", "actual": "默认仍为 Start→Options、Back→Create；触摸操作为启用触摸模拟后按住 Back 再按 R3，已在文档说明。未确认目标游戏确实需要不同映射。", "gap": "若真机证明默认键不满足，再按规格加可撤销局部兼容配置。"},
        "B05": {"state": "待真机", "actual": "未执行：需唯一虚拟目标、桥接先就绪、短按 20 次/长按 5 次及返回/详情/切窗/重连验证。", "gap": "缺少游戏与观察记录。"},
        "C01": {
            "commands": command("test-padlink"),
            "assertions": [contains("test-padlink", "feedback::fake_clock_replay_reports_per_side_stats ... ok")],
            "actual": "feedback.rs 逐侧 SideStats 与上游批次/拒绝/帧/灯色冲突计数保留；诊断开启时输出 FEEDBACK_DIAG，无逐帧打印。",
            "gap": "未在真实游戏中采集长时统计。",
        },
        "C02": {
            "commands": command("test-padlink"),
            "assertions": [
                contains("test-padlink", "feedback::disable_reenable_requires_fresh_effect ... ok"),
                contains("test-padlink", "feedback::disable_clears_pulse_segment_and_both_sides ... ok"),
                contains("test-padlink", "feedback::same_cycle_toggle_and_rebuild_do_not_replay ... ok"),
            ],
            "actual": "反馈关断逐侧重置并立即输出零，保留握把/肩键与输入；重开需新鲜指令；模式 1/2/3、单侧、同循环开关、重建由测试覆盖。",
            "gap": "未在真实 DS 上确认停止后无残振。",
        },
        "C03": {
            "commands": command("test-padlink"),
            "assertions": [
                contains("test-padlink", "feedback::enable_flush_confirms_before_arming_and_keeps_one_shot_new_command ... ok"),
                contains("test-padlink", "viiper::tests::enable_flush_does_not_submit_new_press_before_confirmation ... ok"),
                contains("test-padlink", "feedback::gate_blocks_stale_batches_and_preserves_grips ... ok"),
            ],
            "actual": "关闭→开启先以旧输入执行一次 flush 交换消费旧闩锁，不提交新输入、不重复按下沿；交换成功确认后才武装并提交新输入一次；交换失败保持未武装待重试；旧阻力不复活，握把/灯色保留。",
            "gap": "flush 依赖引擎每次 exchange 消费闩锁的现有契约，未改帧长度。",
        },
        "C04": {
            "commands": command("test-padlink", "test-engine"),
            "assertions": [
                contains("test-padlink", "feedback::normal_fire_after_long_press_recovers_after_valid_release ... ok"),
                contains("test-padlink", "feedback::disabled_zones_do_not_spend_the_pulse_budget ... ok"),
                contains("test-padlink", "feedback::range_effects_and_explicit_off_release_cleanly ... ok"),
                contains("test-padlink", "feedback::deliberate_short_bursts_preserve_both_sides_and_grips ... ok"),
                contains("test-padlink", "feedback::all_zone_masks_follow_each_enabled_level_and_disable_gaps ... ok"),
                contains("test-padlink", "feedback::full_range_pulse_waits_for_a_pull_and_quiets_on_release ... ok"),
                contains("test-padlink", "feedback::frequency_updates_keep_hysteresis_at_the_active_zone_boundary ... ok"),
                contains("test-engine", "win::native::tests::pulse_handoff_to_resistance_is_immediate ... ok"),
                contains("test-engine", "win::pulse::tests::early_tap_after_release_is_dropped_without_blocking_future_taps ... ok"),
                contains("test-padlink", "feedback::irregular_pulse_cadence_and_long_off_recovery_stay_within_budget ... ok"),
                contains("test-padlink", "feedback::delayed_tick_at_budget_boundary_is_reserved_before_publication ... ok"),
                contains("test-padlink", "feedback::pulse_deadline_tracks_published_expiry_and_clears_on_off ... ok"),
                contains("test-engine", "win::bridge::tests::separate_poll_clocks_keep_regular_bursts_and_bound_overload ... ok"),
                contains("test-engine", "win::bridge::tests::repeated_bridge_samples_stop_independently_of_the_producer ... ok"),
                contains("test-padlink", "feedback::fresh_pulse_passes_only_after_quiet_release_and_window_recovery ... ok"),
                contains("test-padlink", "feedback::pulse_guard_keeps_static_resistance_and_segment_untouched ... ok"),
                contains("test-engine", "win::native::tests::pulse_cutoff_boundary_and_gap_evidence ... ok"),
            ],
            "actual": "脉冲预算按实际发布帧间隔结算（零帧/关闭/模式切换/长间隔均结算），1 s 滑窗目标上限 650 ms，桥接端预留 48 ms，输出进程独立计时并预留 28 ms；保护触发后从脉冲停止时计算 150 ms 静默，额度恢复后接受下一次新请求。过早的短按不补发，也不重新计时。已覆盖行程分区、完全松开、短连射、脉冲切阻力、不规则节奏/长关闭后恢复/静默释放后首个合法脉冲/双侧独立/静态阻力/显式关闭均有回归测试。",
            "gap": "系统长时间阻塞、写入耗时及真实连射手感待真机确认。",
        },
        "C05": {
            "commands": command("test-engine", "test-padlink"),
            "assertions": [
                contains("test-engine", "win::native::tests::pulse_cutoff_boundary_and_gap_evidence ... ok"),
                contains("test-engine", "win::native::tests::rumble_owners_and_clear ... ok"),
            ],
            "actual": "render 请求/最终输出/释放原因进入统计；Schedule 测试覆盖 649/650/651 边界、释放重发一次、快速换边、仅扳机路径；ds_usb 触发/灯色闩锁按 generation 隔离。",
            "gap": "最终 HID 写入成功字节与真实退振待真机。",
        },
        "C06": {
            "commands": command("usbip"),
            "assertions": usbip_assertions,
            "measured": usbip_bench,
            "actual": "usbip_loopback.py 无负载/满反馈负载输入基准记录 p50/p95/p99/max 与丢键数（见 measured，lost=0）。",
            "gap": "Python USB/IP 回环，不等于真实游戏消费。",
        },
        "C07": {"state": "待真机", "actual": "未执行：需游戏内 ABXY 每键 20 次、按住 RT 各 5 次、摆荡/暂停/切窗/退出矩阵与 C-OUT/C-IN 分别留证。", "gap": "缺少真实游戏与观察者。"},
        "D01": {"state": "缺资料", "actual": "本轮只做离线验证，缺少用户实际运行的游戏版本及启动方式。", "gap": "需玩家确认实际启动器标题/版本/云串流。"},
        "D02": {
            "commands": command("test-padlink", "test-engine"),
            "assertions": [
                contains("test-padlink", "feedback::rgb_valid_black_release_and_generation ... ok"),
                contains("test-engine", "win::ds_usb::tests::lightbar_is_latched_merged_and_not_replayed_across_generations ... ok"),
            ],
            "actual": "ASB14 灯条位解码、冲突释放优先、RGB 有效黑色/释放与跨会话隔离由 padlink/engine 测试覆盖。",
            "gap": "未验证真实游戏灯色流。",
        },
        "D03": {
            "commands": command("test-padlink", "test-desktop", "test-web"),
            "assertions": [
                contains("test-padlink", "feedback::rgb_valid_black_release_and_generation ... ok"),
                contains("test-desktop", "session::telemetry::tests::lightbar_line_keeps_static_color_and_marks_release ... ok"),
                regex("test-web", r"ℹ fail 0", "Web 测试无失败"),
            ],
            "actual": "诊断色块默认关闭；BT_HAPTICS_DIAGNOSTICS=1 时输出 LIGHTBAR 状态/颜色/来源/年龄，静态色不超时清黑，释放清历史；UI 显示“主机请求色”。",
            "gap": "未在真实 DualSense 兼容会话中观察主机请求色；来源进程未确认。",
        },
        "D04": {"state": "缺资料", "actual": "三道门槛均缺证据：未确认 GTA VI PC 原生版本、无游戏实际颜色流样本、无北通 70 6D 可逆临时灯控公开接口；按规格停止实体写入。", "gap": "需要游戏/硬件资料与另行授权。"},
        "D05": {"state": "未开始", "actual": "D04 未通过，按规格禁止设计或启用实体灯控、写入持久灯效槽或宣称 PS5 同款。", "gap": "不适用当前阶段。"},
        "E01": {"state": "缺资料", "actual": "未取得授权录音（站立背景/混合动作/保留集），未伪造分轨；机制验证使用合成非音乐噪声与冲击。", "gap": "需玩家提供同地点 30–60 s 录音与时间标注。"},
        "E02": {
            "commands": command("kp40e-default", "kp40e-background", "kp40e-zelda-background", "test-engine"),
            "assertions": kp40e_assertions + [
                contains("test-engine", "voice::tests::stalled_worker_never_blocks_capture_and_queue_is_bounded ... ok"),
                contains("test-engine", "voice::tests::disconnected_worker_degrades_without_blocking ... ok"),
                contains("test-engine", "voice::tests::pending_score_cannot_reenable_a_disconnected_backend ... ok"),
                contains("test-engine", "voice::tests::live_worker_matches_inline_on_the_same_audio_boundary ... ok"),
            ],
            "measured": [line for key in ("kp40e-default", "kp40e-background", "kp40e-zelda-background")
                         for line in log(key).splitlines() if line.startswith("PASS: KP40E")],
            "actual": "kp40e_replay.py 调用桌面 --encode-defaults/--encode-settings 生成 1552 字节设置，经真实引擎 --replay rhythm 回放合成 48 kHz 立体声；默认、默认+背景、塞尔达预设+背景三组 --live 离线与实时最大绝对差均为 0；语音 worker 改为采集线程零等待、按音频块序号延迟 4 块采纳分数，慢推理/满队列/模型断开均非阻塞降级。",
            "gap": "未用真实游戏/真实 KP40E 设备输出；实时差值为软件管线原始通道值。",
        },
        "E03": {
            "state": "受限交付", "commands": command("e03"), "assertions": e03_assertions,
            "measured": [line for line in log("e03").splitlines() if line.startswith("E03 ")],
            "actual": "评估器按规格重写；6 秒合成场景 P0 背景事件 [0,0,2,2,2,2]/max=2、召回 5/5；P3 背景 0、召回 5/5、峰值不变；新增标注窗外非零时长/占空比指标 P0 [0,0,602.5,607.5,417.5,417.5]/max=667.5 → P3 [0,0,155,150,0,0]/max=155（≤30%），并断言离线与实时一致；已交付“塞尔达·音效优先”手动预设。",
            "gap": "只有 5 次合成冲击，未达到 Spec 的实景样本量（强动作≥30、弱动作≥20、保留集、盲序 A/B）；格鲁德小镇实景待验证。",
        },
        "E04": {"state": "未开始", "actual": "E03 的现有选项通过合成样本检查，仍缺少实景数据，暂未新增 DSP 算法或开关。", "gap": "若真机 E06 未达标再评估。"},
        "E05": {
            "commands": command("test-web"),
            "assertions": [exit_ok("test-web"), regex("test-web", r"ℹ fail 0", "Web 测试无失败")],
            "actual": "game-presets.js 提供“塞尔达 · 旷野之息 / 王国之泪 · 音效优先”手动预设（focusEffects/harmonicSuppression/impactProtection 开启，autoGain 关闭，四通道，无肩键）；Web 测试断言预设字段。",
            "gap": "未增加前后试听专用按钮；使用现有预设切换与恢复默认/备份。",
        },
        "E06": {"state": "待真机", "actual": "未执行：需同手柄同场景盲序 A/B、站立与战斗分开、40 精英两握把/两扳机、保留集与一键还原。", "gap": "缺少现场材料与真机。"},
        "Z01": {
            "commands": command("test-feedback-evidence"),
            "assertions": [exit_ok("test-feedback-evidence"), regex("test-feedback-evidence", r"Ran [1-9]\d* tests[\s\S]*OK", "N1 证据工具测试通过")],
            "actual": "反馈证据工具消费带命令/构建哈希/时间/实际退出码的结果文件；每任务目录在 artifacts/feedback/<ID>/<runId>/ 新建且拒绝覆盖旧运行记录；缺少输入标未验证（导入状态未开始+说明），失败日志/非零退出码/缺少必需断言标需返工；Spec HTML 支持 --spec 显式指定。",
            "gap": "证据为离线结果，真机项单列待验证。",
        },
        "Z02": {
            "commands": command("test-feedback-evidence"),
            "assertions": [exit_ok("test-feedback-evidence"), regex("test-feedback-evidence", r"Ran [1-9]\d* tests[\s\S]*OK", "验收 JSON 生成工具测试通过")],
            "actual": "验收 JSON 已由结果文件重新生成 BT-Haptics-spec-progress.json 与 runs.json，状态区分离线通过/待真机/缺资料/未开始/受限交付/需返工，未把真机项标为已验收。",
            "gap": "需用户在恢复真机后完成已验收状态。",
        },
        "Z03": {
            "commands": command("publish-local", "source-export", "source-clean-build"),
            "assertions": [exit_ok("publish-local")] + clean_assertions,
            "actual": f"{action}。候选 SHA-256 {rec.build}。解包重建{'一致' if clean_ok else '未通过'}。",
            "gap": "未运行真实游戏/驱动变更。",
        },
    }
    errors = installation_errors(env, build, out, root_exe)
    failed = derive_states(tests, out, rec.build, errors)
    failed.extend(k for k, v in rec.records.items() if v["exitCode"] != 0)
    if failed and args.install_root:
        env["rollback_requested"] = True
        tests["Z03"].update(state="需返工", actual="验证未通过，已请求回滚根目录 EXE。")
    results = {
        "schema": "bt-feedback-results-v1",
        "runId": run_id,
        "generatedAt": utc_now(),
        "environment": env,
        "build": build,
        "tasks": tests,
    }
    results_path = out / "results.json"
    results_path.write_text(json.dumps(results, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(redact(f"wrote {results_path}"))
    print(json.dumps(build, indent=2))
    if failed:
        raise SystemExit("verification failed: " + ", ".join(failed))


if __name__ == "__main__":
    main()
