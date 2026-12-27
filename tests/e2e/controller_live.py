# SPDX-License-Identifier: GPL-3.0-only
"""Opt-in Windows acceptance checks. Uses a separate data directory and never
changes driver settings. Default invocation only reads the selected controller.
--motors pulses the six physical channels. --sessions uses low gains.
--dualsense briefly attaches a virtual controller without hiding the real pad.
"""
import argparse
import ctypes as ct
import json
import os
from pathlib import Path
import socket
import struct
import wave
import winsound
import uuid
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
from contextlib import contextmanager


def require(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def until(sample, ready, timeout=5):
    deadline = time.monotonic() + timeout
    while True:
        value = sample()
        if ready(value):
            return value
        if time.monotonic() >= deadline:
            raise RuntimeError("Timed out waiting for " + sample.__name__)
        time.sleep(.1)


class Player:
    def __init__(self, exe, root):
        self.exe = exe
        self.root = root
        self.client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        self.token = None
        self.owned = None

    def call(self, path, body=None, *, method=None, tag=None, expected=200):
        data = None if body is None else json.dumps(body).encode()
        headers = {"Content-Type": "application/json", "X-BT-Haptics-Request": "1"}
        if self.token:
            headers["X-BT-Haptics-Token"] = self.token
        if tag:
            headers["If-Match"] = tag
        req = urllib.request.Request(self.base + path, data, headers, method=method)
        try:
            res = self.client.open(req, timeout=20)
        except urllib.error.HTTPError as e:
            res = e
        with res:
            value = json.load(res)
            require(res.status == expected, f"{path.split('?')[0]} HTTP {res.status}: {value.get('error') if isinstance(value,dict) else ''}")
            return value, res.headers.get("ETag")

    def get(self, path):
        return self.call(path)[0]

    def status(self):
        value = self.get("session")
        if value["state"] == "error":
            raise RuntimeError(value["message"])
        return value

    def devices(self):
        scan = self.get("devices?details=true")
        require(len(scan["devices"]) == 1, scan["issue"] or "Connect exactly one supported gamepad")
        d = scan["devices"][0]
        require(d["modelCode"] == "KP70C" and d["access"] == "ready" and d["input"]
                and d["channelCount"] == 6 and not d["sessionAttached"], "Expected a ready KP70C in XInput mode")
        require("path" not in d and "reportPath" not in d, "Internal HID path exposed")
        self.target = {"pid": d["pid"], "deviceId": d["id"]}
        self.device = "devices/" + d["settingsKey"] + "/"
        self.query = "?deviceId=" + d["id"]
        print("PASS controller", d["modelCode"], d["pid"], d["transport"], d["status"], flush=True)

    @contextmanager
    def launch(self):
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            self.base = f"http://127.0.0.1:{s.getsockname()[1]}/api/"
            port = str(s.getsockname()[1])
        env = dict(os.environ, BT_HAPTICS_DATA_DIR=str(self.root))
        proc = subprocess.Popen([self.exe, "--no-browser", "--port", port], env=env)
        token_file = self.root / "api-token.txt"
        try:
            def started():
                require(proc.poll() is None, "Test launcher exited. Check for an existing instance.")
                if token_file.exists():
                    try:
                        return self.get("health")["ok"]
                    except OSError:
                        pass
                return False
            until(started, bool, 10)
            self.token = token_file.read_text().strip()
            status = self.get("status")
            require(Path(status["profileDirectory"]).samefile(self.root) and not status["session"]["workerActive"],
                    "Unexpected player data directory or active session")
            self.devices()
            yield
        finally:
            self.token = None
            if proc.poll() is None:
                # Only the test instance, after its session has been stopped.
                @ct.WINFUNCTYPE(ct.c_bool, ct.c_void_p, ct.c_ssize_t)
                def close(hwnd, _):
                    pid = ct.c_ulong()
                    ct.windll.user32.GetWindowThreadProcessId(ct.c_void_p(hwnd), ct.byref(pid))
                    if pid.value == proc.pid and ct.windll.user32.GetClassNameW(ct.c_void_p(hwnd), name, 128) and name.value == "BT.Haptics.Desktop":
                        ct.windll.user32.PostMessageW(ct.c_void_p(hwnd), 0x10, 0, 0)
                    return True
                name = ct.create_unicode_buffer(128)
                ct.windll.user32.EnumWindows(close, 0)
                try:
                    proc.wait(timeout=12)
                except subprocess.TimeoutExpired:
                    proc.terminate()
                    proc.wait(timeout=5)
                    raise
                require(not token_file.exists(), "Token remained after shutdown")

    def inputs(self):
        def read_rate():
            return next((r for r in self.get("status")["inputRates"] if r["deviceId"] == self.target["deviceId"]), {})
        rate = until(read_rate, lambda r: r.get("hertz") and r.get("battery") is not None, 18)
        print("PASS input rate", rate["hertz"], "Hz, battery", rate["battery"], flush=True)
        for kind in ("input", "buttons"):
            def read():
                return self.get("test/" + kind + "/" + self.target["pid"] + self.query)
            v = until(read, lambda item: item and item.get("available") and item.get("deviceId") == self.target["deviceId"])
            require(len(v["axes"]) == 4 and len(v["triggers"]) == 2 and isinstance(v["buttons"], int), "Malformed input report")
            print("PASS", kind, "axes", v["axes"], "triggers", v["triggers"], "buttons", v["buttons"], flush=True)
        print("Serial readable:", bool(self.get(self.device + "serial")["serial"]))
        drivers = self.get("drivers")
        print("Drivers:", drivers["message"], "HidHide:", drivers["hidHideInstalled"], "CLI:", drivers["hidHideCliAvailable"])

    def motors(self):
        require(not self.status()["workerActive"], "Busy")
        for i, channel in enumerate(("LB", "RB", "left grip", "right grip", "LT", "RT")):
            result, _ = self.call("test/motor", {**self.target, "channel": i})
            require(result["ok"], "Motor diagnostic failed")
            print("PASS motor send/clear", channel, flush=True)
            time.sleep(.3)


    @contextmanager
    def running(self, mode, tag, **options):
        result, _ = self.call("session/start", {**self.target, "mode": mode, **options}, tag=tag)
        sid = result["sessionId"]
        try:
            status = until(self.status, lambda s: s["running"], 18)
            require(status["sessionId"] == sid and status["workerActive"], "Unexpected session")
            require(not status["dualSenseIsolation"], "Unexpected physical isolation")
            self.call("session/stop", {"sessionId": str(uuid.uuid4())}, expected=409)
            yield sid
        finally:
            if self.get("session")["workerActive"]:
                self.call("session/stop", {"sessionId": sid})
            result = until(self.status, lambda s: not s["workerActive"], 12)
            require(result["state"] == "stopped" and not result["sessionId"], "Stop failed")
            print("PASS stopped", result["message"], flush=True)

    def test_forza(self):
        until(self.status, lambda s: s["state"] == "waiting")
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sender:
            frame = bytearray(324)
            frame[319] = 2
            struct.pack_into("<f", frame, 256, 10.)
            for tick in range(1, 41):
                struct.pack_into("<II", frame, 0, 1, 20*tick)
                sender.sendto(frame, ("127.0.0.1", 5300))
                time.sleep(.02)
                status = self.status()
                race = (status["diagnostics"] or {}).get("race")
                if status["state"] == "running" and race and race["speedKmh"] == 36 and race["gear"] == 2:
                    break
            else:
                raise RuntimeError("No FH5 telemetry received")
        until(self.status, lambda s: s["state"] == "waiting" and not (s["diagnostics"] or {}).get("race"))
        print("PASS simulated FH5 packet and expiry", flush=True)

    def audio(self, mode, **options):
        path = self.device + "profile"
        profile, tag = self.call(path)
        profile.update(shoulder=False, trigger=False, grip=True, audioGrip=True, gripGain=8,
                       shoulderGain=6, kick=3, base=0, adaptiveTriggers=False, audioResponse=mode,
                       blendEnabled=False, dialogueStrength=0, channels=None)
        saved, newtag = self.call(path+self.query, profile, method="PUT", tag=tag)
        require(saved["audioResponse"] == mode and self.call(path) == (saved, newtag), "Profile or ETag mismatch")
        if tag != newtag:
            self.call(path+self.query, profile, method="PUT", tag=tag, expected=412)
        with self.running("audio", newtag, **options) as sid:
            if mode == "forza":
                self.test_forza()
                return
            state = until(self.status, lambda s: s["playbackRevision"] and not s["playbackGainPending"] and len(s["history"]) >= 6)
            gain = {"gain": -3, "playbackRevision": state["playbackRevision"]}
            updated, _ = self.call("session/playback-gain", gain, method="PUT")
            require(updated["playbackGain"] == -3, "Gain update failed")
            self.call("session/playback-gain", dict(gain, playbackRevision=str(uuid.uuid4())), method="PUT", expected=409)
            print("PASS", mode, state["state"], state["engine"], "padBound", state["padBound"], "gain", -3, flush=True)
            if mode == "continuous":
                require(state["padBound"], "Failed to bind XInput")
            if mode == "rhythm":
                saved.update(blendEnabled=True, adaptiveShare=25)
                query = path+self.query+"&sessionId="
                self.call(query+str(uuid.uuid4()), saved, method="PUT", tag=newtag, expected=409)
                value, _ = self.call(query+sid, saved, method="PUT", tag=newtag)
                require(value["blendEnabled"] and value["adaptiveShare"] == 25, "Blend save failed")
                until(self.status, lambda s: len(s["history"]) > 10 and s["diagnostics"])
                print("PASS live mix and six-channel diagnostics", flush=True)

    def sessions(self):
        require(self.get("audio/default-playback")["name"] and self.get("audio/render-formats"), "No playback")
        self.audio("continuous")
        self.audio("rhythm")
        self.audio("forza")
        # A silent stream belonging to this test creates a selectable WASAPI session.
        filename = self.root / "silent.wav"
        with wave.open(str(filename), "wb") as dest:
            dest.setparams((2, 2, 48000, 48000, "NONE", ""))
            dest.writeframes(bytes(48000*4))
        winsound.PlaySound(str(filename), winsound.SND_FILENAME | winsound.SND_ASYNC | winsound.SND_LOOP | winsound.SND_NODEFAULT)
        try:
            def own_process():
                return next((x["id"] for x in self.get("audio/processes") if x["pid"] == os.getpid()), None)
            self.audio("adaptive", audioProcessId=until(own_process, bool))
        finally:
            winsound.PlaySound(None, 0)
        self.get(self.device+"backup/audio")

    def dualsense(self):
        path = self.device + "dualsense"
        profile, tag = self.call(path)
        profile.update(gains=[5]*4, motionEnabled=True, triggerEffects=False)
        _, tag = self.call(path+self.query, profile, method="PUT", tag=tag)
        with self.running("dualsense", tag, isolatePhysical=False):
            live = until(self.status, lambda s: s["dualSenseStage"] == "native-ready" and s["virtualReportRateHz"], 8)
            require(live["padBound"], "Bridge pad not bound")
            print("PASS native DualSense", live["virtualReportRateHz"], "Hz", live["triggerState"], flush=True)
        self.devices()


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("exe", type=Path, nargs="?", default=Path("BT-Haptics.exe"))
    cli.add_argument("--motors", action="store_true")
    cli.add_argument("--sessions", action="store_true")
    cli.add_argument("--dualsense", action="store_true")
    args = cli.parse_args()
    with tempfile.TemporaryDirectory(prefix="bt-live-") as root:
        player = Player(args.exe.resolve(strict=True), Path(root))
        with player.launch():
            player.inputs()
            if args.motors:
                player.motors()
            if args.sessions:
                player.sessions()
            if args.dualsense:
                player.dualsense()
            saved = player.call(player.device+"profile")
        if args.sessions or args.dualsense:
            with player.launch():
                require(player.call(player.device+"profile") == saved, "Profile changed after restart")
                print("PASS restart and profile persistence")


if __name__ == "__main__":
    main()
