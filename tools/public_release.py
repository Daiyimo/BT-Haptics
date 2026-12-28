# SPDX-License-Identifier: GPL-3.0-only
"""Audit a public launcher and build separate player/source archives."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
from zipfile import ZipFile, ZIP_DEFLATED

FORBIDDEN = {
    "kp70hapticsengine.exe", "kunpengbridge.exe", "libviiper.dll",
    "hidhidesetup.exe", "usbipsetup.exe", "onnxruntime.dll", "silero_vad.onnx",
}
SOURCE_MANIFEST = "SOURCE-MANIFEST.txt"
SOURCE_MANIFEST_HEADER = "# BT-Haptics source manifest v1"


def audit_bundle(path, extracted, components):
    extracted.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as work:
        checker = Path(work) / "audit.exe"
        subprocess.run(["rustc", "--edition", "2024", "-O", str(Path(__file__).with_name("audit.rs")),
                        "-o", str(checker)], check=True)
        subprocess.run([str(checker), str(path), *(str(p) for p in components)], check=True)
    return [{"name": p.name, "size": p.stat().st_size,
             "sha256": hashlib.sha256(p.read_bytes()).hexdigest()} for p in components]


def source_files(root):
    tracked = tracked_paths(root)
    exact = ("LICENSE", "THIRD_PARTY_NOTICES.md", "CHANGELOG.md", "rust-toolchain.toml", "desktop/Cargo.toml", "desktop/Cargo.lock", "desktop/build.rs", "SECURITY.md",
             "tools/cargo.ps1", "tools/win_check.rs", "tools/audit.rs", "engine/Cargo.lock", "engine/Cargo.toml", "engine/rust-toolchain.toml", "src/BT-Haptics.Web/tray.ico",
             "docs/public-release.md", "tools/publish.ps1", "tools/build-engine.ps1", "tools/collect-licenses.ps1", "tools/public_release.py",
             "tools/test-public-release.ps1", "tools/haptics_replay.py", "tools/haptics_adapter.py",
             "tools/kp40e_replay.py", "tools/feedback_evidence.py", "tools/feedback_collect.py",
             "tools/check-kp70c-light.mjs", "docs/spec-voice-haptics.md")
    for name in exact:
        if name not in tracked:
            raise SystemExit(f"required source file is not tracked: {name}")
        yield root / name
    allowed = {".js", ".mjs", ".json", ".html", ".css", ".rs", ".svg", ".png", ".jpg", ".py"}
    groups = ('engine/src', 'desktop/src', 'src/BT-Haptics.Web/wwwroot', 'tests')
    for group in groups:
        for path in sorted((root / group).rglob("*")):
            relative = path.relative_to(root)
            if (path.is_file() and path.suffix in allowed
                    and not {"bin", "obj", "Native", "target", "node_modules"}.intersection(relative.parts)
                    and path.name != "game-levels.js"
                    and (path.suffix not in {".jpg", ".png", ".svg"}
                         or path.name in {"public-pad.svg", "kunpeng706d.png", "ds5.png"})
                    and relative.as_posix() in tracked):
                yield path


def tracked_paths(root):
    """Read Git's index, or the manifest carried inside an extracted source archive."""
    manifest = root / SOURCE_MANIFEST
    entries = None
    if manifest.is_file():
        lines = manifest.read_text(encoding="utf-8").splitlines()
        if lines and lines[0] == SOURCE_MANIFEST_HEADER:
            entries = {line for line in lines[1:] if line}
            if not entries or any(Path(line).is_absolute() or ".." in Path(line).parts for line in entries):
                entries = None
    detail = ""
    try:
        top = subprocess.run(["git", "-C", str(root), "rev-parse", "--show-toplevel"], capture_output=True)
        if top.returncode == 0 and Path(top.stdout.decode("utf-8", errors="replace").strip()).resolve() == Path(root).resolve():
            result = subprocess.run(["git", "-C", str(root), "ls-files", "--cached", "-z"], capture_output=True)
            if result.returncode == 0:
                return {entry.decode("utf-8") for entry in result.stdout.split(b"\0") if entry}
            detail = result.stderr.decode("utf-8", errors="replace").strip()
        elif top.returncode != 0:
            detail = top.stderr.decode("utf-8", errors="replace").strip()
    except OSError as error:
        detail = str(error)
    if entries is not None:
        return entries
    raise SystemExit("source packing requires a Git work tree or the SOURCE-MANIFEST.txt from a source archive: " + detail)


def manifest_text(root, files):
    return SOURCE_MANIFEST_HEADER + "\n" + "".join(file.relative_to(root).as_posix() + "\n" for file in files)


def pack(args):
    root, player, vendor, output = map(Path, (args.root, args.player, args.vendor, args.output))
    source_out = output / f"BT-Haptics-{args.version}-source.zip"
    player_out = output / f"BT-Haptics-{args.version}-win-x64.zip"
    sources = list(source_files(root))
    info = {"version": args.version, "commit": None, "dirty": None}
    if (root / ".git").exists():
        revision = subprocess.run(["git", "rev-parse", "--verify", "HEAD"], cwd=root, capture_output=True, text=True)
        if revision.returncode == 0:
            info["commit"] = revision.stdout.strip()
            info["dirty"] = bool(subprocess.check_output(["git", "status", "--porcelain"], cwd=root))
    build_info = json.dumps(info, indent=2) + "\n"
    (player / "BUILD-INFO.json").write_text(build_info, encoding="utf8", newline="\n")
    with ZipFile(source_out, "w", ZIP_DEFLATED, strict_timestamps=False) as archive:
        archive.writestr("BUILD-INFO.json", build_info)
        for file in sources:
            archive.write(file, file.relative_to(root).as_posix())
        archive.writestr(SOURCE_MANIFEST, manifest_text(root, sources))
        for f in sorted(vendor.rglob("*")):
            if f.is_file():
                archive.write(f, "engine/vendor/" + f.relative_to(vendor).as_posix())
        archive.writestr(".cargo/config.toml",
            '[source.crates-io]\nreplace-with = "vendored-sources"\n'
            '[source.vendored-sources]\ndirectory = "engine/vendor"\n')
        archive.writestr("README.md", (root / "docs/public-release.md").read_text(encoding="utf-8-sig"))
    with ZipFile(player_out, "w", ZIP_DEFLATED, strict_timestamps=False) as archive:
        for file in sorted(player.rglob("*")):
            if file.is_file():
                if file.name.lower() in FORBIDDEN or file.suffix.lower() in (".dll", ".onnx"):
                    raise SystemExit(f"unexpected player file: {file.name}")
                archive.write(file, file.relative_to(player).as_posix())
    required = {"README.md", "LICENSE", "THIRD_PARTY_NOTICES.md", "CHANGELOG.md", "BUILD-INFO.json"}
    with ZipFile(source_out) as archive:
        if not required.issubset(archive.namelist()) or len(set(archive.namelist())) != len(archive.namelist()):
            raise SystemExit("missing release documents or duplicate source entries")
        bad = [n for n in archive.namelist() if n.lower().endswith((".exe", ".dll", ".onnx"))
               or Path(n).name.lower() in FORBIDDEN]
        if bad or archive.testzip():
            raise SystemExit(f"unexpected source payload or CRC failure: {bad}")
    with ZipFile(player_out) as archive:
        if archive.testzip() or not (required | {"BT-Haptics.exe"}).issubset(archive.namelist()):
            raise SystemExit("incomplete player archive")
        for name in ("LICENSE", "THIRD_PARTY_NOTICES.md", "CHANGELOG.md"):
            if archive.read(name) != (root / name).read_bytes():
                raise SystemExit(f"stale player document: {name}")
    (output / "SHA256SUMS.txt").write_text(
        "".join(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n" for p in (player_out, source_out)),
        encoding="ascii")


def pack_licenses(legal, output):
    modules = Path(__file__).resolve().parents[1] / "third_party/libviiper/viiper-go-sources.zip"
    with ZipFile(output, "x", ZIP_DEFLATED, strict_timestamps=False) as archive, ZipFile(modules) as vendor:
        for path in sorted(legal.rglob("*")):
            if path.is_file():
                archive.write(path, path.relative_to(legal).as_posix())
        for name in vendor.namelist():
            if Path(name).name in {"LICENSE", "NOTICE", "modules.txt"}:
                archive.writestr("libviiper/" + name, vendor.read(name))
    with ZipFile(output) as archive:
        required = {"LICENSE", "THIRD_PARTY_NOTICES.md", "BUILD-INFO.json", "rust-std/COPYRIGHT-library.html",
                    "libviiper/VIIPER-NOTICE.txt", "libviiper/ApexSenseBridge-LICENSE.txt",
                    "libviiper/Go-LICENSE.txt", "libviiper/LICENSE.txt", "libviiper/LLVM-LICENSE.txt",
                    "libviiper/COPYING.MinGW-w64-runtime.txt", "libviiper/vendor/modules.txt"}
        if archive.testzip() or not required.issubset(archive.namelist()):
            raise SystemExit("Missing full runtime notices")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    subs = cli.add_subparsers(dest="mode", required=True)
    audit = subs.add_parser("audit")
    audit.add_argument("exe", type=Path)
    audit.add_argument("extract", type=Path)
    audit.add_argument("components", type=Path, nargs="+")
    notices = subs.add_parser("licenses")
    notices.add_argument("legal", type=Path)
    notices.add_argument("output", type=Path)
    make = subs.add_parser("pack")
    for key in ("root", "player", "vendor", "output", "version"):
        make.add_argument(key)
    args = cli.parse_args()
    if args.mode == "licenses":
        pack_licenses(args.legal, args.output)
    elif args.mode == "audit":
        entries = audit_bundle(args.exe, args.extract, args.components)
        (args.extract / "bundle-inventory.json").write_text(json.dumps(entries, indent=2) + "\n", encoding="utf-8")
        print(f"PASS: outer bundle checked ({len(entries)} entries)")
    else:
        pack(args)


if __name__ == "__main__":
    main()
