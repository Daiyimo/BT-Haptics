# SPDX-License-Identifier: GPL-3.0-only
import subprocess
import sys
import tempfile
import types
import unittest
import zipfile
from unittest import mock
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import public_release
try:
    import bridge_source
except ModuleNotFoundError:
    bridge_source = None

REQUIRED = ("LICENSE", "THIRD_PARTY_NOTICES.md", "CHANGELOG.md", "rust-toolchain.toml", "desktop/Cargo.toml", "desktop/Cargo.lock", "desktop/build.rs", "SECURITY.md",
            "tools/cargo.ps1", "tools/win_check.rs", "tools/audit.rs", "engine/Cargo.lock", "engine/Cargo.toml", "engine/rust-toolchain.toml", "src/BT-Haptics.Web/tray.ico",
            "docs/public-release.md", "tools/publish.ps1", "tools/build-engine.ps1", "tools/collect-licenses.ps1",
            "tools/public_release.py", "tools/test-public-release.ps1", "tools/haptics_replay.py",
            "tools/haptics_adapter.py", "tools/kp40e_replay.py", "tools/feedback_evidence.py",
            "tools/feedback_collect.py", "tools/check-kp70c-light.mjs",
            "docs/spec-voice-haptics.md")
SOURCE = "desktop/src/Tracked.rs"
PREVIEW = "padlink/src/Tracked.rs"


def make_repo(root):
    for name in REQUIRED:
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("required", encoding="utf-8")
    for name in (SOURCE, PREVIEW):
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("// tracked", encoding="utf-8")
    subprocess.run(["git", "init", "-q"], cwd=root, check=True)
    subprocess.run(["git", "add", *REQUIRED, SOURCE, PREVIEW], cwd=root, check=True)


class SourcePackTests(unittest.TestCase):
    @unittest.skipIf(bridge_source is None, "audio-only source archive")
    def test_full_package_includes_all_rust_sources_and_build_scripts(self):
        tracked = public_release.tracked_paths(ROOT)
        expected = {name for name in tracked if name.endswith((
            ".rs", "Cargo.toml", "Cargo.lock", ".py", ".ps1", ".js", ".mjs", ".html", ".css"
        ))}
        packed = {p.relative_to(ROOT).as_posix() for p in bridge_source.bridge_files(ROOT)}
        self.assertIn("src/BT-Haptics.Web/tray.ico", packed)
        public_art = {"src/BT-Haptics.Web/wwwroot/public-pad.svg",
                      "src/BT-Haptics.Web/wwwroot/flydigi-apex5-generic.svg"}
        self.assertFalse(public_art & tracked)
        self.assertFalse(public_art & packed)
        self.assertIn("engine/src/win/pulse.rs", packed)
        self.assertIn("docs/specs/dualsense-auto-routing.matrix.json", packed)
        self.assertIn("docs/dualsense-auto-routing-verification.md", packed)
        for file in ("AGENTS.md", "docs/acceptance-contract.md", "tests/acceptance-contract.json",
                     "tools/acceptance_contract.py", "tools/verify_local_launcher.py",
                     "tests/test_acceptance_contract.py", "tests/e2e/device_contract_static.py",
                     "tests/e2e/bundled_contract_isolated.py", "tools/build-wireless-candidates.ps1",
                     "tools/build-raw-probe.ps1",
                     "docs/flydigi-wireless-evidence.md"):
            self.assertIn(file, packed)
        self.assertIn("tests/fixtures/dualsense-auto-routing.matrix.json", packed)
        self.assertIn("tests/fixtures/rc27-page-stop-evidence.json", packed)
        self.assertIn("tests/fixtures/rc28-wired-raw-evidence.json", packed)
        self.assertIn("docs/flydigi-raw-probe.md", packed)
        self.assertFalse(expected - packed, sorted(expected - packed))
        # A standalone raw build tool and historical anonymous fixture are
        # source material only; no compiled raw candidate or other PE is packed.
        self.assertFalse(any(name.lower().endswith((".exe", ".dll")) for name in packed))
        self.assertFalse(any(name.endswith((".cs", ".csproj", ".sln")) for name in tracked))

    def test_untracked_source_files_are_not_packed(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            make_repo(root)
            (root / "desktop/src/LocalOnly.rs").write_text("// local", encoding="utf-8")
            (root / "padlink/src/LocalOnly.rs").write_text("// local", encoding="utf-8")
            # Even if generic controller art were accidentally tracked,
            # the source export must not let it back into a public package.
            generic = ["src/BT-Haptics.Web/wwwroot/public-pad.svg",
                       "src/BT-Haptics.Web/wwwroot/flydigi-apex5-generic.svg"]
            for name in generic:
                p = root / name
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text("<svg/>", encoding="utf8")
            subprocess.run(["git", "add", *generic], cwd=root, check=True)
            names = {path.relative_to(root).as_posix() for path in public_release.source_files(root)}
            self.assertFalse(set(generic) & names)
            self.assertIn(SOURCE, names)
            self.assertIn("src/BT-Haptics.Web/tray.ico", names)
            self.assertNotIn("desktop/src/LocalOnly.rs", names)
            self.assertIn("LICENSE", names)
            self.assertIn("THIRD_PARTY_NOTICES.md", names)
            self.assertIn("CHANGELOG.md", names)
            if bridge_source is None:
                return  # the public source archive intentionally omits the bridge dev tool
            preview = {path.name for path in bridge_source.preview_sources(root, public_release.tracked_paths(root))}
            self.assertEqual({"Tracked.rs"}, preview)
            with self.assertRaises(SystemExit) as error:
                bridge_source.bridge_files(root)
            self.assertIn("not tracked", str(error.exception))

    def test_source_manifest_roundtrip_without_git(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "repo"
            root.mkdir()
            make_repo(root)
            (root / "desktop/src/LocalOnly.rs").write_text("// local", encoding="utf-8")
            originals = {path.relative_to(root).as_posix() for path in public_release.source_files(root)}
            self.assertNotIn("desktop/src/LocalOnly.rs", originals)
            vendor = Path(temp) / "vendor"
            (vendor / "crate").mkdir(parents=True)
            (vendor / "crate/Cargo.toml").write_text("version = 1", encoding="utf-8")
            player = Path(temp) / "player"
            player.mkdir()
            (player / "BT-Haptics.exe").write_bytes(b"test fixture")
            for name in ("LICENSE", "THIRD_PARTY_NOTICES.md", "CHANGELOG.md", "README.md"):
                (player / name).write_text("required", encoding="utf8")
            out = Path(temp) / "out"
            out.mkdir()
            public_release.pack(types.SimpleNamespace(root=str(root), player=str(player), vendor=str(vendor),
                                                       output=str(out), version="test"))
            extracted = Path(temp) / "extracted"
            with zipfile.ZipFile(out / "BT-Haptics-test-source.zip") as archive:
                archive.extractall(extracted)
                with zipfile.ZipFile(out / "BT-Haptics-test-win-x64.zip") as player_zip:
                    for name in ("LICENSE", "THIRD_PARTY_NOTICES.md", "CHANGELOG.md", "BUILD-INFO.json"):
                        self.assertEqual(archive.read(name), player_zip.read(name))
            self.assertFalse((extracted / ".git").exists())
            self.assertTrue((extracted / public_release.SOURCE_MANIFEST).is_file())
            self.assertEqual(originals, {path.relative_to(extracted).as_posix()
                                         for path in public_release.source_files(extracted)})
            with mock.patch.object(public_release.subprocess, "run", side_effect=FileNotFoundError("git")):
                self.assertEqual(originals, {path.relative_to(extracted).as_posix()
                                             for path in public_release.source_files(extracted)})
            subprocess.run(["git", "init", "-q"], cwd=Path(temp), check=True)
            self.assertEqual(originals, {path.relative_to(extracted).as_posix()
                                         for path in public_release.source_files(extracted)})
            (extracted / "desktop/src/LocalOnly.rs").write_text("// local again", encoding="utf-8")
            self.assertNotIn("desktop/src/LocalOnly.rs",
                             {path.relative_to(extracted).as_posix() for path in public_release.source_files(extracted)})
            again = Path(temp) / "again"
            again.mkdir()
            public_release.pack(types.SimpleNamespace(root=str(extracted), player=str(player),
                                                       vendor=str(extracted / "engine/vendor"),
                                                       output=str(again), version="again"))
            with zipfile.ZipFile(again / "BT-Haptics-again-source.zip") as archive:
                self.assertIn(SOURCE, archive.namelist())
                self.assertNotIn("desktop/src/LocalOnly.rs", archive.namelist())
                self.assertIn(public_release.SOURCE_MANIFEST, archive.namelist())


if __name__ == "__main__":
    unittest.main()
