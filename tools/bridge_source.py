# SPDX-License-Identifier: GPL-3.0-only
"""Export bridge sources and optionally vendor Rust for distribution."""
import argparse
from hashlib import sha256
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

from public_release import SOURCE_MANIFEST, manifest_text, source_files, tracked_paths

ROOT = Path(__file__).resolve().parents[1]
EXTRA = (
    "tools/publish-github-exe.ps1", "tools/build-viiper-ci.ps1", "tools/release_notes.py",
    "AGENTS.md", "docs/acceptance-contract.md", "tools/acceptance_contract.py", "tools/verify_local_launcher.py",
    "tools/test-bridge-output.ps1", ".github/workflows/ci.yml",
    "docs/open-bridge.md", "docs/binary-inventory.md", "docs/release.md",
    "docs/architecture.md", "docs/testing.md", "docs/compatibility.md",
    "docs/kp70c-light-preview.md", "docs/flydigi-wireless-grip-lab.md", "docs/flydigi-wireless-evidence.md",
    "docs/flydigi-raw-probe.md",
    "docs/specs/dualsense-auto-routing.matrix.json", "docs/dualsense-auto-routing-verification.md",
    "docs/bridge-web-loopback-2026-12-14.md", "tools/package-bridge-web-lab.ps1",
    "tools/test-ds-loopback.ps1", "tools/test-desktop-release.ps1", "tools/bridge_source.py", "tools/publish-local.ps1",
    "tools/build-wireless-candidates.ps1", "tools/build-raw-probe.ps1",
    "src/KunpengBridge.Preview/README.md", "padlink/Cargo.toml", "padlink/Cargo.lock",
    "third_party/libviiper/licenses/COPYING",
    "third_party/libviiper/licenses/COPYING.MinGW-w64-runtime.txt",
    "third_party/libviiper/licenses/COPYING.MinGW-w64.txt",
    "third_party/libviiper/licenses/COPYING.winpthreads.txt",
    "third_party/libviiper/licenses/COPYING.winstorecompat.txt",
    "third_party/libviiper/licenses/VIIPER-NOTICE.txt", "third_party/libviiper/licenses/ApexSenseBridge-LICENSE.txt",
    "third_party/libviiper/licenses/Go-LICENSE.txt",
    "third_party/libviiper/licenses/LLVM-LICENSE.txt",
    "third_party/libviiper/Build.ps1", "third_party/libviiper/LICENSE.txt",
    "third_party/libviiper/README.md", "third_party/libviiper/Verify-Pe.py",
    "third_party/libviiper/viiper-go-sources.zip", "third_party/libviiper/viiper-go-sources.sha256",
    "third_party/libviiper/viiper-go-proxy.sha256",
    "third_party/libviiper/viiper-v0.7.0-source.sha256",
    "third_party/libviiper/viiper-v0.7.0-source.zip",
    "third_party/libviiper/viiper-v0.7.0-asb14.patch",
    "third_party/libviiper/bth-sized-log.patch",
)


def preview_sources(root, tracked):
    return sorted(path for folder in ("padlink/src", "padlink/tests")
                  for path in (root / folder).rglob("*.rs")
                  if path.relative_to(root).as_posix() in tracked)


def bridge_files(root):
    tracked = tracked_paths(root)
    missing = [name for name in EXTRA if name not in tracked]
    if missing:
        raise SystemExit("required bridge source file is not tracked: " + ", ".join(missing))
    return [*source_files(root), *(root / name for name in EXTRA), *preview_sources(root, tracked)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--vendor", type=Path, help="Locked Rust sources from the public packaging stage")
    parser.add_argument("--info", type=Path, help="Verified full build identity")
    args = parser.parse_args()
    output = args.output
    vendor_files = []
    if args.vendor:
        if not args.vendor.is_dir():
            raise SystemExit(f"Rust vendor directory is missing: {args.vendor}")
        vendor_files = sorted(path for path in args.vendor.rglob("*") if path.is_file())
        if not vendor_files or any(path.is_symlink() or path.suffix.lower() in {".exe", ".dll", ".onnx"}
                                   for path in vendor_files):
            raise SystemExit("Invalid Rust source dependencies")
    for name in ("viiper-v0.7.0-source", "viiper-go-sources"):
        upstream = ROOT / f"third_party/libviiper/{name}.zip"
        if sha256(upstream.read_bytes()).hexdigest() != upstream.with_suffix(".sha256").read_text().strip().lower():
            raise SystemExit(f"{name} source digest mismatch")
        with ZipFile(upstream) as archive:
            if archive.testzip() or any(n.lower().endswith((".exe", ".dll", ".zip")) or
                                        archive.read(n).startswith(b"MZ") for n in archive.namelist()):
                raise SystemExit(f"Unexpected {name} archive")
    files = bridge_files(ROOT)
    output.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(output, "x", ZIP_DEFLATED, strict_timestamps=False) as archive:
        for path in sorted(files):
            if path.is_symlink() or path.read_bytes().startswith(b"MZ"):
                raise SystemExit(f"Unexpected payload: {path}")
            archive.write(path, path.relative_to(ROOT).as_posix())
        archive.writestr(SOURCE_MANIFEST, manifest_text(ROOT, files))
        if args.info:
            archive.write(args.info, "BUILD-INFO.json")
        if args.vendor:
            for path in vendor_files:
                archive.write(path, "engine/vendor/" + path.relative_to(args.vendor).as_posix())
            archive.writestr(".cargo/config.toml",
                '[source.crates-io]\nreplace-with = "vendored-sources"\n'
                '[source.vendored-sources]\ndirectory = "engine/vendor"\n')
        archive.writestr("README.md", "# BT-Haptics\n\n[完整版构建](docs/release.md) · [桥接开发说明](docs/open-bridge.md) · [纯音频版](docs/public-release.md)\n")
    with ZipFile(output) as archive:
        expected = len(files) + 2 + int(bool(args.info)) + (len(vendor_files) + 1 if args.vendor else 0)
        if archive.testzip() or len(archive.namelist()) != expected or len(set(archive.namelist())) != expected:
            raise SystemExit("Bad source archive")
    print(f"{sha256(output.read_bytes()).hexdigest()}  {output.name}")


if __name__ == "__main__":
    main()
