# SPDX-License-Identifier: GPL-3.0-only
"""Audit a public launcher and build separate player/source archives."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import struct
import subprocess
from zipfile import ZipFile, ZIP_DEFLATED
import zlib

MARK = bytes.fromhex("8b1202b96a612038727b930214d7a03213f5b9e6efae3318ee3b2dce24b36aae")
FORBIDDEN = {
    "kp70hapticsengine.exe", "kunpengbridge.exe", "libviiper.dll",
    "hidhidesetup.exe", "usbipsetup.exe", "onnxruntime.dll", "silero_vad.onnx",
}
PREFIXES = ("kunpengbridge.preview",)
OWN_DLLS = {"BT-Haptics.Core.dll", "BT-Haptics.dll"}
SOURCE_MANIFEST = "SOURCE-MANIFEST.txt"
SOURCE_MANIFEST_HEADER = "# BT-Haptics source manifest v1"


def read_string(stream):
    length = 0
    for shift in range(0, 35, 7):
        (part,) = struct.unpack("B", stream.read(1))
        length |= (part & 127) << shift
        if not part & 128:
            return stream.read(length).decode("utf-8")
    raise ValueError("invalid bundle name")


def audit_bundle(path, extracted):
    blob = path.read_bytes()
    marker = blob.find(MARK)
    if marker < 8 or not blob.startswith(b"MZ"):
        raise SystemExit("not a .NET apphost")
    (head,) = struct.unpack_from("<q", blob, marker - 8)
    assert marker < head < len(blob)
    stream = io.BytesIO(blob)
    stream.seek(head)
    major, minor, count = struct.unpack("<III", stream.read(12))
    assert major == 6 and 0 < count < 10000
    read_string(stream)
    stream.seek(40, 1)
    entries = []
    found = set()
    extracted.mkdir(parents=True, exist_ok=True)
    for _ in range(count):
        offset, size, packed, kind = struct.unpack("<qqqB", stream.read(25))
        name = read_string(stream)
        key = name.replace("\\", "/").rsplit("/", 1)[-1].lower()
        if key in FORBIDDEN or key.startswith(PREFIXES) or key.endswith(".onnx"):
            raise SystemExit(f"forbidden payload: {name}")
        if name in OWN_DLLS:
            assert 0 < offset < head and offset + (packed or size) <= head
            raw = blob[offset:offset + (packed or size)]
            plain = zlib.decompress(raw, wbits=-15) if packed else raw
            assert len(plain) == size and name not in found
            (extracted / name).write_bytes(plain)
            found.add(name)
        entries.append({"name": name, "type": kind, "size": size})
    assert found == OWN_DLLS
    return entries


def source_files(root):
    tracked = tracked_paths(root)
    exact = ("LICENSE", "THIRD_PARTY_NOTICES.md", "CHANGELOG.md", "global.json", "Directory.Build.props", "BT-Haptics.sln", "SECURITY.md",
             "engine/build.rs", "engine/src/SettingsLayout.cs", "engine/Cargo.lock", "engine/Cargo.toml", "engine/rust-toolchain.toml", "src/BT-Haptics.Web/tray.ico",
             "docs/public-release.md", "tools/publish.ps1", "tools/build-engine.ps1", "tools/collect-licenses.ps1", "tools/public_release.py",
             "tools/test-public-release.ps1", "tools/haptics_replay.py", "tools/haptics_adapter.py",
             "docs/spec-voice-haptics.md")
    for name in exact:
        if name not in tracked:
            raise SystemExit(f"required source file is not tracked: {name}")
        yield root / name
    allowed = {".cs", ".csproj", ".js", ".mjs", ".json", ".html", ".css", ".rs", ".svg", ".png", ".jpg", ".py"}
    groups = ("engine/src", "src/BT-Haptics.Core", "src/BT-Haptics.Web",
              "src/Shared", "tests", "tools/PublicBundleAudit")
    for group in groups:
        for path in sorted((root / group).rglob("*")):
            relative = path.relative_to(root)
            if (path.is_file() and path.suffix in allowed
                    and not {"bin", "obj", "Native", "target", "node_modules"}.intersection(relative.parts)
                    and path.name not in {"game-levels.js", "SettingsLayout.cs"}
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
    with ZipFile(source_out, "w", ZIP_DEFLATED) as archive:
        archive.writestr("BUILD-INFO.json", build_info)
        for file in sources:
            archive.write(file, file.relative_to(root).as_posix())
        archive.writestr(SOURCE_MANIFEST, manifest_text(root, sources))
        for f in sorted(vendor.rglob("*")):
            if f.is_file():
                archive.write(f, "engine/vendor/" + f.relative_to(vendor).as_posix())
        archive.writestr("engine/.cargo/config.toml",
            '[source.crates-io]\nreplace-with = "vendored-sources"\n'
            '[source.vendored-sources]\ndirectory = "vendor"\n')
        archive.writestr("README.md", (root / "docs/public-release.md").read_text(encoding="utf-8-sig"))
    with ZipFile(player_out, "w", ZIP_DEFLATED) as archive:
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
    with ZipFile(output, "x", ZIP_DEFLATED) as archive, ZipFile(modules) as vendor:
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
        entries = audit_bundle(args.exe, args.extract)
        (args.extract / "bundle-inventory.json").write_text(json.dumps(entries, indent=2) + "\n", encoding="utf-8")
        print(f"PASS: outer bundle checked ({len(entries)} entries)")
    else:
        pack(args)


if __name__ == "__main__":
    main()
