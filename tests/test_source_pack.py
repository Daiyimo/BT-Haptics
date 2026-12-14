# SPDX-License-Identifier: GPL-3.0-only
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))
import public_release
import bridge_source


class SourcePackTests(unittest.TestCase):
    def test_untracked_source_files_are_not_packed(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "src/BT-Haptics.Core").mkdir(parents=True)
            (root / "src/BT-Haptics.Core/Tracked.cs").write_text("// tracked", encoding="utf-8")
            (root / "src/BT-Haptics.Core/LocalOnly.cs").write_text("// local", encoding="utf-8")
            (root / "src/KunpengBridge.Preview").mkdir(parents=True)
            (root / "src/KunpengBridge.Preview/Tracked.cs").write_text("// tracked", encoding="utf-8")
            (root / "src/KunpengBridge.Preview/LocalOnly.cs").write_text("// local", encoding="utf-8")
            subprocess.run(["git", "init", "-q"], cwd=root, check=True)
            required = ("LICENSE", "global.json", "Directory.Build.props", "BT-Haptics.sln", "SECURITY.md",
                        "engine/Cargo.lock", "engine/Cargo.toml", "engine/rust-toolchain.toml",
                        "docs/public-release.md", "tools/publish.ps1", "tools/build-engine.ps1",
                        "tools/public_release.py", "tools/test-public-release.ps1")
            for name in required:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("required", encoding="utf-8")
            subprocess.run(["git", "add", *required, "src/BT-Haptics.Core/Tracked.cs",
                            "src/KunpengBridge.Preview/Tracked.cs"], cwd=root, check=True)
            names = {path.relative_to(root).as_posix() for path in public_release.source_files(root)}
            self.assertIn("src/BT-Haptics.Core/Tracked.cs", names)
            self.assertNotIn("src/BT-Haptics.Core/LocalOnly.cs", names)
            self.assertIn("LICENSE", names)
            preview = {path.name for path in bridge_source.preview_sources(root, public_release.tracked_paths(root))}
            self.assertEqual({"Tracked.cs"}, preview)


if __name__ == "__main__":
    unittest.main()
