# SPDX-License-Identifier: GPL-3.0-only
"""Export reviewable bridge sources without legacy resources or offline Go cache."""
import argparse
from hashlib import sha256
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

from public_release import SOURCE_MANIFEST, manifest_text, source_files, tracked_paths

ROOT = Path(__file__).resolve().parents[1]
EXTRA = (
    "docs/open-bridge.md", "docs/binary-inventory.md", "THIRD_PARTY_NOTICES.md",
    "docs/bridge-web-loopback-2026-12-14.md", "tools/package-bridge-web-lab.ps1",
    "tools/test-ds-loopback.ps1", "tools/bridge_source.py",
    "src/KunpengBridge.Preview/README.md", "src/KunpengBridge.Preview/KunpengBridge.Preview.csproj",
    "third_party/libviiper/Build.ps1", "third_party/libviiper/LICENSE.txt",
    "third_party/libviiper/README.md", "third_party/libviiper/Verify-Pe.py",
    "third_party/libviiper/viiper-go-sources.zip", "third_party/libviiper/viiper-go-sources.sha256",
    "third_party/libviiper/viiper-go-proxy.sha256",
    "third_party/libviiper/viiper-v0.7.0-source.sha256",
    "third_party/libviiper/viiper-v0.7.0-source.zip",
    "third_party/libviiper/viiper-v0.7.0-asb14.patch",
)


def preview_sources(root, tracked):
    return sorted(path for path in (root / "src/KunpengBridge.Preview").glob("*.cs")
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
    output = parser.parse_args().output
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
    with ZipFile(output, "x", ZIP_DEFLATED) as archive:
        for path in sorted(files):
            if path.is_symlink() or path.read_bytes().startswith(b"MZ"):
                raise SystemExit(f"Unexpected payload: {path}")
            archive.write(path, path.relative_to(ROOT).as_posix())
        archive.writestr(SOURCE_MANIFEST, manifest_text(ROOT, files))
        archive.writestr("README.md", "# BT-Haptics\n\n[桥接开发说明](docs/open-bridge.md) · [公开版](docs/public-release.md)\n")
    with ZipFile(output) as archive:
        if archive.testzip() or len(set(archive.namelist())) != len(files) + 2:
            raise SystemExit("Bad source archive")
    print(f"{sha256(output.read_bytes()).hexdigest()}  {output.name}")


if __name__ == "__main__":
    main()
