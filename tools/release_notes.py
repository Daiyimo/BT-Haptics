# SPDX-License-Identifier: GPL-3.0-only
# Copyright (c) 2026 Daiyimo
"""Build GitHub release notes for a tagged version from CHANGELOG.md.

CI calls this for every v* tag so the draft release carries the real change
list instead of a fixed one-liner. The changelog is the single source of
truth; this only reformats the matching section and adds the download link,
the upgrade note and the attachment list.
"""
import argparse
import re
import sys
from pathlib import Path

HEADING = re.compile(r"^## \[(?P<version>[^\]]+)\]")
TAG = re.compile(r"^v(?P<version>[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?)$")

REPOSITORY = "https://github.com/Daiyimo/BT-Haptics"
UPGRADE_NOTE = ("升级前请停止触觉或 DS 兼容会话，从托盘退出旧版本，再打开新 EXE。"
                "完整版自带 .NET 运行时和本次重建的桥接组件，无需另外替换 DLL。")


def version_from_tag(tag):
    """Return the product version encoded in a vX.Y.Z[-suffix] tag."""
    match = TAG.match(tag)
    if not match:
        raise ValueError(f"Not a release tag: {tag}")
    return match.group("version")


def changelog_section(text, version):
    """Return the body of the `## [version]` section, without the heading."""
    lines = text.splitlines()
    start = None
    for index, line in enumerate(lines):
        match = HEADING.match(line)
        if match and match.group("version") == version:
            start = index + 1
            break
    if start is None:
        raise KeyError(f"CHANGELOG.md has no section for {version}")
    end = len(lines)
    for index in range(start, len(lines)):
        if HEADING.match(lines[index]):
            end = index
            break
    body = lines[start:end]
    while body and not body[0].strip():
        body.pop(0)
    while body and not body[-1].strip():
        body.pop()
    if not body:
        raise ValueError(f"CHANGELOG.md section for {version} is empty")
    return "\n".join(body)


def build_notes(tag, changelog, previous_tag=None):
    """Return the release body for `tag` given the full CHANGELOG text."""
    version = version_from_tag(tag)
    section = changelog_section(changelog, version)
    executable = f"BT-Haptics-{version}-win-x64.exe"
    download = f"{REPOSITORY}/releases/download/{tag}/{executable}"
    parts = [
        "## 北通鲲鹏系列 · Windows x64 预发布版",
        "",
        f"**[下载 {executable}]({download})**",
        "",
        UPGRADE_NOTE,
        "",
        "### 本次更新",
        "",
        section,
        "",
        "### 随附文件",
        "",
        f"- `{executable}` — 完整版，自带运行时",
        f"- `BT-Haptics-{version}-source.zip` — 对应源码",
        f"- `BT-Haptics-{version}-runtime-licenses.zip` — 运行时许可",
        "- `BUILD-INFO.json`、`SHA256SUMS.txt` — 构建信息与校验清单",
    ]
    if previous_tag:
        parts += ["", f"[查看完整变更]({REPOSITORY}/compare/{previous_tag}...{tag})"]
    return "\n".join(parts) + "\n"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True, help="release tag, e.g. v1.3.0-rc.12")
    parser.add_argument("--changelog", default="CHANGELOG.md")
    parser.add_argument("--previous-tag", default=None)
    parser.add_argument("--output", default=None, help="write here instead of stdout")
    args = parser.parse_args(argv)

    changelog = Path(args.changelog).read_text(encoding="utf-8")
    try:
        notes = build_notes(args.tag, changelog, args.previous_tag)
    except (KeyError, ValueError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    if args.output:
        Path(args.output).write_text(notes, encoding="utf-8")
    else:
        sys.stdout.write(notes)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
