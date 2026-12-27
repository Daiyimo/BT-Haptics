# SPDX-License-Identifier: GPL-3.0-only
"""KP40E (PID 5194/5195) replay entry: actual desktop-normalized 1552-byte settings
plus synthetic 48 kHz stereo PCM through the real Rust rhythm worker.

No device, game audio or user data is touched. Output CSV columns keep the
engine's raw 0-255 values and add a stimulus column (not UI percentages).
"""
import argparse
import json
import math
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DESKTOP = ROOT / "desktop/target/release/BT-Haptics.exe"
ENGINE = ROOT / "engine/target/release/bt-haptics-engine.exe"
DEVICE = {
    "pid": "5194", "name": "北通鲲鹏40 精英版", "modelCode": "KP40E",
    "path": "fixture", "shoulders": False, "direct": True, "linear": True,
    "linearEffects": True, "nativeRhythm": True, "input": True, "access": "ready",
}


def desktop_settings(desktop, profile=None):
    with tempfile.TemporaryDirectory(prefix="kp40e-") as tmp:
        device_file = Path(tmp) / "device.json"
        device_file.write_text(json.dumps(DEVICE, ensure_ascii=False), encoding="utf-8")
        args = [str(desktop), "--encode-defaults", str(device_file)]
        if profile is not None:
            profile_file = Path(tmp) / "profile.json"
            profile_file.write_text(json.dumps(profile, ensure_ascii=False), encoding="utf-8")
            args = [str(desktop), "--encode-settings", str(device_file), str(profile_file)]
        text = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              check=True, timeout=30).stdout.decode("ascii").strip()
    raw = bytes.fromhex(text)
    if len(raw) != 1552:
        raise RuntimeError(f"desktop encoder returned {len(raw)} bytes, expected 1552")
    return raw


def tone(freq, t):
    return math.sin(2.0 * math.pi * freq * t)


def build_pcm(background=False, rate=48000):
    """silence, left impact, silence, right impact, silence, both, silence."""
    segments = [
        ("silence", 0.20, 0.0, 0.0, 0.0),
        ("left-impact", 0.30, 1.0, 0.0, 120.0),
        ("silence", 0.35, 0.0, 0.0, 0.0),
        ("right-impact", 0.30, 0.0, 1.0, 120.0),
        ("silence", 0.35, 0.0, 0.0, 0.0),
        ("both-impact", 0.30, 1.0, 1.0, 120.0),
        ("silence", 0.50, 0.0, 0.0, 0.0),
    ]
    pcm = bytearray()
    labels = []
    n = 0
    for name, seconds, left, right, freq in segments:
        frames = int(round(seconds * rate))
        for i in range(frames):
            t = (n + i) / rate
            impact = tone(freq, t) if freq else 0.0
            l = left * impact
            r = right * impact
            if background:
                # Steady musical chord with slow amplitude movement.
                l += 0.35 * (tone(220.0, t) + 0.6 * tone(330.0, t)) * (0.8 + 0.2 * tone(0.7, t))
                r += 0.35 * (tone(220.0, t) + 0.6 * tone(440.0, t)) * (0.8 + 0.2 * tone(0.7, t))
            pcm += struct.pack("<ff", l, r)
        labels.extend([name] * frames)
        n += frames
    return bytes(pcm), labels


def run_replay(engine, settings, pcm, live=False):
    mode = "rhythm-live" if live else "rhythm"
    result = subprocess.run([str(engine), "--replay", mode], input=settings + pcm,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=True, timeout=75)
    lines = result.stdout.decode("utf-8").splitlines()
    header = lines[0].split(",")
    rows = [dict(zip(header, line.split(","))) for line in lines[1:] if line]
    return header, rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--desktop", type=Path, default=DESKTOP)
    parser.add_argument("--engine", type=Path, default=ENGINE)
    parser.add_argument("--profile", type=Path, help="optional profile JSON encoded by the desktop")
    parser.add_argument("--background", action="store_true", help="add steady music-like background")
    parser.add_argument("--live", action="store_true", help="also run the real-time frontend and compare")
    parser.add_argument("--out", type=Path, help="write CSV with time, stimulus and raw channel values")
    args = parser.parse_args()
    args.desktop = args.desktop.resolve()
    args.engine = args.engine.resolve()
    if args.profile:
        args.profile = args.profile.resolve()
    profile = json.loads(args.profile.read_text(encoding="utf-8")) if args.profile else None
    settings = desktop_settings(args.desktop, profile)
    pcm, labels = build_pcm(args.background)
    header, rows = run_replay(args.engine, settings, pcm, False)
    if len(rows) != len(pcm) // 8 // 120:
        raise RuntimeError(f"unexpected replay rows: {len(rows)}")
    # KP40E has no shoulder channels: 0/1 must stay zero for every stimulus.
    for row in rows:
        if row["lb"] != "0" or row["rb"] != "0":
            raise RuntimeError("KP40E shoulder channels are not zero")
    # Left-only impact must not drive the right grip/trigger, and vice versa.
    for row, label in ([] if args.background else zip(rows, labels[::120])):
        if label == "left-impact":
            if row["right"] != "0" or row["rt"] != "0":
                raise RuntimeError("left-only stimulus leaked into right channels")
        elif label == "right-impact":
            if row["left"] != "0" or row["lt"] != "0":
                raise RuntimeError("right-only stimulus leaked into left channels")
    # Release tails may ring into the first 150 ms of a silence segment; after
    # that every channel must be zero.
    block_labels = labels[::120]
    tail = 60  # 60 * 2.5 ms = 150 ms
    index = 0
    while not args.background and index < len(rows):
        if block_labels[index] != "silence":
            index += 1
            continue
        start = index
        while index < len(rows) and block_labels[index] == "silence":
            index += 1
        for row in rows[start + tail:index]:
            if any(int(row[c]) for c in ("lb", "rb", "left", "right", "lt", "rt")):
                raise RuntimeError(f"silence segment produced output at {row['ms']} ms")
    # Trigger columns are zero when the profile disables trigger output.
    if profile is not None and not (profile.get("trigger") or profile.get("adaptiveTriggers")):
        if any(int(r["lt"]) or int(r["rt"]) for r in rows):
            raise RuntimeError("disabled trigger channels emitted output")
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        with args.out.open("w", encoding="utf-8", newline="") as f:
            f.write("ms,stimulus,lb,rb,left,right,lt,rt\n")
            for row, label in zip(rows, labels[::120]):
                f.write(f"{row['ms']},{label},{row['lb']},{row['rb']},{row['left']},{row['right']},{row['lt']},{row['rt']}\n")
    report = f"PASS: KP40E desktop-encoded settings ({len(settings)} bytes), unselected channels zero, raw CSV rows={len(rows)}"
    if args.live:
        _, live_rows = run_replay(args.engine, settings, pcm, True)
        if len(live_rows) != len(rows):
            raise RuntimeError("live replay row count differs")
        columns = ["lb", "rb", "left", "right", "lt", "rt"]
        diff = max(abs(int(a[c]) - int(b[c])) for a, b in zip(rows, live_rows) for c in columns)
        if diff > 1:
            raise RuntimeError(f"offline vs live replay differs by {diff}")
        report += f", live-vs-offline max diff={diff}"
    print(report)


if __name__ == "__main__":
    sys.exit(main())
