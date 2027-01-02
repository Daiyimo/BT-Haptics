#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Real-browser regression for explicit all-computer playback endpoints (North S6 fixture).

The document and assets are the real current wwwroot. Every /api response is a
strict in-memory mock; no launcher, service, audio device, HID/XInput, real
network, or system setting is touched. The customer path is driven through the
page: explicitly check 全电脑声音, choose a non-default headphone endpoint (distinct
from the Steam process), apply an adaptive concrete game, save, start, stop, then
remove the endpoint and verify there is no fallback.

`--web-root` exists only to replay a pre-fix baseline copy kept under artifacts;
the default is the current src/BT-Haptics.Web/wwwroot.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
import time
from pathlib import Path
from urllib.parse import urlsplit

from playwright.sync_api import sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))
import webui_e2e as e2e

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_WEB = ROOT / "src/BT-Haptics.Web/wwwroot"
ORIGIN = "http://127.0.0.1:43210"
TOKEN = "synthetic-playback-endpoint-token"
CSP = ("default-src 'none'; script-src 'self'; style-src 'self'; "
       "img-src 'self' blob:; connect-src 'self'; font-src 'self'; "
       "frame-ancestors 'none'; base-uri 'none'")
HEADPHONE_ID = "{0.0.0.00000000}.{aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa}"
SPEAKER_ID = "{0.0.0.00000000}.{bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb}"
HEADPHONE_NAME = "耳机 (Realtek High Definition Audio)"
SPEAKER_NAME = "扬声器 (Realtek High Definition Audio)"
STEAM_ID = "4321:987654321"
GAME_ID = "wukong"
GAME_NAME = "黑神话：悟空"


def js(value):
    return json.dumps(value, ensure_ascii=False)


def stopped_session():
    return {
        "state": "stopped", "running": False, "workerActive": False, "sessionId": None,
        "engine": None, "message": "", "audioSourceScope": None,
        "playbackEndpoint": "", "playbackEndpointName": "",
        "playbackGainPending": False, "playbackGeneration": 0, "playbackGain": 0,
    }


def s6_device():
    return {
        "id": "s6-fixture", "settingsKey": "s6-fixture", "pid": "5173",
        "modelCode": "KP70C", "name": "北通鲲鹏70 6D升级款",
        "art": "kunpeng706d.png", "transport": "usb", "channelCount": 6,
        "details": "KP70C · 20BC:5173", "input": True, "sessionAttached": False,
        "access": "ready", "shoulders": True, "direct": True,
        "nativeRhythm": True, "nativeButtons": True, "forceTriggers": True,
        "status": "肩键震动 · 握把震动 · 扳机力反馈",
        "hardwareCapabilities": e2e.s6_hardware_capabilities(),
        "dsBridge": {
            "version": 1, "policy": "S6", "eligible": True, "reason": None,
            "shoulders": True, "triggerKind": "force", "pulseEmulation": False,
            "motion": True, "isolation": True,
        },
    }


def initial_profile():
    return {
        "sourceMode": "custom",
        "audioResponse": "rhythm",
        "audioSourceExplicit": False,
        "gamePreset": None,
        "grip": True, "audioGrip": True, "gripGain": 50, "gripThreshold": 5,
        "shoulder": True, "shoulderGain": 65, "shoulderThreshold": 2,
        "trigger": False, "triggerPress": False, "shoulderPress": False,
        "adaptiveTriggers": False, "adaptiveResistance": False,
        "adapterInput": False, "base": 0, "kick": 0, "start": 0,
        "frequency": 20, "sensitivity": 100, "triggerThreshold": 20,
        "channels": [None] * 6,
        "effects": {},
        "closeAction": "ask",
        "voiceFilter": "balanced",
        "impactProtection": True,
    }


class Fixture:
    """Strict, in-memory API mock; unexpected requests fail the test."""

    def __init__(self, web_root: Path):
        self.web_root = web_root
        self.device = s6_device()
        self.scan = {"devices": [self.device], "issue": None}
        self.status = {
            "version": "fixture", "build": "fixture", "port": 0,
            "profileDirectory": "fixture-profile", "logDirectory": "fixture-log",
            "session": stopped_session(), "activeDevice": None, "inputRates": [],
            "drivers": {}, "keepAwake": {"responding": False, "message": "fixture"},
            "configurationWarning": "",
        }
        self.profile = initial_profile()
        self.profile_tag = '"s6-profile"'
        self.options_tag = '"s6-options"'
        self.presets_tag = '"s6-presets"'
        self.dualsense_tag = '"s6-dualsense"'
        self.endpoints = [
            {"id": HEADPHONE_ID, "name": HEADPHONE_NAME, "channels": 2, "rateHz": 48000},
            {"id": SPEAKER_ID, "name": SPEAKER_NAME, "channels": 2, "rateHz": 48000},
        ]
        self.processes = [
            {"id": STEAM_ID, "pid": 4321, "name": "steam.exe"},
            {"id": "8765:123456789", "pid": 8765, "name": "steamwebhelper.exe"},
            {"id": "9001:222222", "pid": 9001, "name": "b1-Win64-Shipping.exe"},
        ]
        self.requests = []
        self.writes = []
        self.errors = []
        self.session_counter = 0
        self.pending_start = None

    @staticmethod
    def json(route, data, etag=None):
        headers = {"ETag": etag} if etag else {}
        return route.fulfill(json=data, headers=headers)

    def route(self, route):
        req = route.request
        parsed = urlsplit(req.url)
        if f"{parsed.scheme}://{parsed.netloc}" != ORIGIN:
            self.errors.append(f"blocked request outside fixture origin: {req.method} {req.url}")
            return route.abort()
        path = parsed.path
        self.requests.append((req.method, path))
        if path.startswith("/api/"):
            return self.api(route, req, path, parsed)
        if req.method != "GET":
            self.errors.append(f"blocked non-GET asset request: {req.method} {path}")
            return route.abort()
        return self.asset(route, path)

    def asset(self, route, path):
        name = path.strip("/")
        if name in ("", "release"):
            body = (self.web_root / "index.html").read_bytes()
            return route.fulfill(body=body, content_type="text/html; charset=utf-8",
                                 headers={"Content-Security-Policy": CSP})
        if name in ("app-icon.ico", "favicon.ico", "favicon.svg", "tray.ico"):
            icon = self.web_root.parent / "tray.ico"
            if not icon.is_file():
                self.errors.append(f"missing fixture icon: {icon}")
                return route.fulfill(status=404, body="missing icon")
            return route.fulfill(body=icon.read_bytes(), content_type="image/x-icon")
        if name == "ps5.png":
            return route.fulfill(body=(self.web_root / "ds5.png").read_bytes(),
                                 content_type="image/png")
        mime = {".js": "text/javascript", ".css": "text/css", ".png": "image/png",
                ".ico": "image/x-icon", ".json": "application/json"}.get(Path(name).suffix)
        if "/" not in name and mime and (self.web_root / name).is_file():
            return route.fulfill(body=(self.web_root / name).read_bytes(), content_type=mime)
        self.errors.append(f"unexpected static asset: {path}")
        return route.fulfill(status=404, body="unexpected asset")

    def api(self, route, req, path, parsed):
        method = req.method
        if method == "GET":
            if path == "/api/devices":
                if not e2e.is_device_scan(req.url):
                    self.errors.append(f"unexpected device scan query: {req.url}")
                    return route.fulfill(status=404, json={"error": "unexpected scan query"})
                return self.json(route, self.scan, '"s6-scan"')
            if path == "/api/status":
                if self.pending_start is not None:
                    self.pending_start["polls"] += 1
                    if self.pending_start["polls"] >= 5:
                        endpoint = self.pending_start["endpoint"]
                        self.status["session"].update(
                            state="running", running=True,
                            playbackEndpoint=endpoint,
                            playbackEndpointName=HEADPHONE_NAME if endpoint == HEADPHONE_ID else "",
                            playbackGeneration=1,
                        )
                        self.pending_start = None
                return self.json(route, self.status)
            if path == "/api/options":
                return self.json(route, {"startAtLogin": False, "keepAwake": False}, self.options_tag)
            if path == "/api/devices/s6-fixture/profile":
                return self.json(route, self.profile, self.profile_tag)
            if path == "/api/devices/s6-fixture/presets":
                return self.json(route, [], self.presets_tag)
            if path == "/api/devices/s6-fixture/dualsense":
                return self.json(route, {"gains": [65] * 4, "enabled": [True] * 4,
                                         "triggerVibration": False}, self.dualsense_tag)
            if path == "/api/devices/s6-fixture/report-rate":
                return self.json(route, {"supported": False, "rateHz": None,
                                         "message": "fixture"})
            if path == "/api/audio/default-playback":
                return self.json(route, {"name": SPEAKER_NAME})
            if path == "/api/audio/processes":
                return self.json(route, self.processes)
            if path == "/api/audio/render-formats":
                return self.json(route, self.endpoints)
            if path == "/api/audio/rear-endpoints":
                return self.json(route, [])
            if path == "/api/games/running":
                return self.json(route, {"matches": [], "complete": True, "catalogCount": 0})
            if path == "/api/games/flydigi-catalog":
                return self.json(route, {"games": [], "evidence": "catalog-metadata-only"})
            if path == "/api/apex-provider/status":
                return self.json(route, {"phase": "idle", "active": False})
            if path == "/api/drivers":
                return self.json(route, {})
            if path == "/api/health":
                return self.json(route, {"ok": True})
            if path == "/api/session":
                return self.json(route, self.status["session"])
            if path == "/api/session/diagnostics":
                return self.json(route, {})
            self.errors.append(f"unmocked API read: {path}")
            return route.fulfill(status=404, json={"error": "unmocked fixture read"})
        if method == "PUT" and path == "/api/devices/s6-fixture/profile":
            body = req.post_data_json
            tag = req.headers.get("if-match")
            self.writes.append({"method": method, "path": path, "body": body,
                                "ifMatch": tag, "query": parsed.query})
            if tag != self.profile_tag:
                return route.fulfill(status=412, json={"error": "fixture profile revision mismatch"})
            self.profile = body
            self.profile_tag = '"s6-profile-saved"'
            return self.json(route, self.profile, self.profile_tag)
        if method == "POST" and path == "/api/session/start":
            body = req.post_data_json
            self.writes.append({"method": method, "path": path, "body": body,
                                "ifMatch": req.headers.get("if-match")})
            self.session_counter += 1
            session_id = f"00000000-0000-4000-8000-{self.session_counter:012d}"
            self.status["session"] = {
                "state": "starting", "running": False, "workerActive": True,
                "sessionId": session_id,
                "engine": "Rust · 自适应游戏触觉",
                "message": "正在启动触觉会话…",
                "audioSourceScope": body.get("audioSourceScope"),
                "sourceMode": self.profile.get("sourceMode"),
                "playbackEndpoint": "",
                "playbackEndpointName": "",
                "playbackGainPending": False, "playbackGeneration": 0, "playbackGain": 0,
                "padBound": True,
            }
            self.status["activeDevice"] = self.device
            # The real host reports the endpoint only after the worker emits
            # AUDIO_ENDPOINT. Keep a starting window so the UI must not fall back
            # to a process label while the endpoint name is still pending.
            self.pending_start = {"polls": 0, "endpoint": body.get("audioEndpointId", "")}
            return self.json(route, {})
        if method == "POST" and path == "/api/session/stop":
            body = req.post_data_json
            self.writes.append({"method": method, "path": path, "body": body,
                                "ifMatch": req.headers.get("if-match")})
            self.pending_start = None
            self.status["session"] = stopped_session()
            self.status["activeDevice"] = None
            return self.json(route, {})
        self.errors.append(f"unmocked API write: {method} {path}")
        return route.fulfill(status=404, json={"error": "unmocked fixture write"})


def ui_snapshot(page):
    return page.evaluate("""() => {
      const text = id => document.getElementById(id)?.textContent?.trim() ?? null;
      const value = id => document.getElementById(id)?.value ?? null;
      const hidden = id => document.getElementById(id)?.hidden ?? null;
      const options = id => Array.from(document.getElementById(id)?.options ?? []).map(o => [o.value, o.textContent]);
      return {
        hash: location.hash,
        toast: text('toast'),
        sourceChecked: document.getElementById('setupSystemAudio')?.checked ?? null,
        playbackLabel: text('setupPlaybackLabel'),
        playback: value('setupPlayback'),
        endpointRowHidden: hidden('setupPlaybackEndpointRow'),
        endpointValue: value('setupPlaybackEndpoint'),
        endpointOptions: options('setupPlaybackEndpoint'),
        processRowHidden: hidden('setupProcessRow'),
        processValue: value('setupAudioProcess'),
        processOptions: options('setupAudioProcess'),
        hint: text('setupPlaybackHint'),
        startDisabled: document.getElementById('sessionButton')?.disabled ?? null,
        startLabel: document.getElementById('sessionButton')?.textContent?.trim() ?? null,
        topbarStopHidden: document.getElementById('topbarStop')?.hidden ?? null,
        quickMix: value('quickMix'),
        gameQuickHidden: hidden('gameQuick'),
        saveDisabled: document.getElementById('basicSave')?.disabled ?? null,
      };
    }""")


def state_snapshot(page):
    return page.evaluate("""async () => {
      const { state } = await import('/state.js');
      const sv = await import('/session-view.js');
      return {
        selectedId: state.selectedId,
        mode: state.mode,
        loading: state.loading,
        saving: state.saving,
        busy: state.busy,
        audioProcessId: state.audioProcessId,
        profile: state.profile,
        selection: state.playbackEndpointSelection ?? null,
        endpoints: state.playbackEndpoints ?? [],
        endpointsLoading: state.playbackEndpointsLoading ?? false,
        endpointsLoaded: state.playbackEndpointsLoaded ?? false,
        hint: state.playbackEndpointHint ?? null,
        defaultPlayback: state.defaultPlayback,
        scope: typeof sv.audioSourceScope === 'function' ? sv.audioSourceScope() : null,
        usesGameAudio: typeof sv.usesGameAudio === 'function' ? sv.usesGameAudio() : null,
        usesExplicitPlaybackEndpoint: typeof sv.usesExplicitPlaybackEndpoint === 'function' ? sv.usesExplicitPlaybackEndpoint() : null,
        playbackEndpointTarget: typeof sv.playbackEndpointTarget === 'function' ? (sv.playbackEndpointTarget()?.id ?? null) : null,
        playbackEndpointBlocked: typeof sv.playbackEndpointBlocked === 'function' ? sv.playbackEndpointBlocked() : null,
        sourceTargetBlocked: typeof sv.sourceTargetBlocked === 'function' ? sv.sourceTargetBlocked() : null,
        session: state.session,
        dirty: Array.from(state.dirty),
        profileTags: state.profileTags,
        devicePolicy: state.devices.find(d => d.id === state.selectedId)?.hardwareCapabilities?.model?.policy ?? null,
      };
    }""")


def safe_ui(page):
    try:
        return ui_snapshot(page)
    except Exception as error:
        return {"error": repr(error)}


def safe_state(page):
    try:
        return state_snapshot(page)
    except Exception as error:
        return {"error": repr(error)}


def wait_js(page, expression, description, timeout=12.0):
    deadline = time.monotonic() + timeout
    last = None
    while True:
        try:
            if page.evaluate(expression):
                return
        except Exception as error:
            last = error
        if time.monotonic() >= deadline:
            raise AssertionError(
                f"{description}: timeout after {timeout}s; last={last!r}\n"
                f"UI={json.dumps(safe_ui(page), ensure_ascii=False)}\n"
                f"STATE={json.dumps(safe_state(page), ensure_ascii=False)}"
            )
        page.wait_for_timeout(50)


def expect(page, checks, name, condition, detail):
    if condition:
        checks.append(name)
        return
    raise AssertionError(
        f"{name}: {detail}\n"
        f"UI={json.dumps(safe_ui(page), ensure_ascii=False)}\n"
        f"STATE={json.dumps(safe_state(page), ensure_ascii=False)}"
    )


def file_sha256(path: Path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(web_root: Path, evidence_dir: Path | None):
    fixture = Fixture(web_root)
    checks = []
    dialogs = []
    browser_log = []
    asset_hashes = {
        "index.html": file_sha256(web_root / "index.html"),
        "game-presets.js": file_sha256(web_root / "game-presets.js"),
        "session-view.js": file_sha256(web_root / "session-view.js"),
        "profile.js": file_sha256(web_root / "profile.js"),
    }
    if evidence_dir:
        evidence_dir.mkdir(parents=True, exist_ok=True)
    with sync_playwright() as pw:
        browser = pw.chromium.launch(
            headless=True, executable_path=os.environ.get("BT_CHROME"),
            args=["--disable-background-networking", "--disable-component-update",
                  "--disable-gamepad-platform"],
        )
        try:
            context = browser.new_context(service_workers="block",
                                          viewport={"width": 1440, "height": 1000})
            context.add_init_script(
                "try { localStorage.setItem('bth-guide-seen', '1'); } catch {};"
                f"try {{ sessionStorage.setItem('bth-api-token', {js(TOKEN)}); }} catch {{}};"
                "Object.defineProperty(navigator, 'getGamepads', { value: () => [] });"
            )
            context.route("**/*", fixture.route)
            page = context.new_page()
            page.on("dialog", lambda dialog: (dialogs.append(dialog.message), dialog.accept()))
            page.on("console", lambda message: browser_log.append(
                f"console.{message.type}: {message.text[:300]}") if message.type == "error" else None)
            page.on("pageerror", lambda error: browser_log.append(f"pageerror: {error}"))
            page.on("response", lambda response: browser_log.append(
                f"http {response.status}: {response.url}") if response.status >= 400 else None)
            page.goto(ORIGIN + "/release/#workspace", wait_until="domcontentloaded")
            wait_js(page, "async () => { const { state } = await import('/state.js'); "
                    "return state.selectedId === 's6-fixture' && !!state.profile && !state.loading && state.mode === 'audio'; }",
                    "S6 fixture profile loaded")
            initial = state_snapshot(page)
            expect(page, checks, "S6 simulated device is selected and its capability policy is S6",
                   initial["devicePolicy"] == "S6" and initial["selectedId"] == "s6-fixture",
                   f"devicePolicy={initial['devicePolicy']!r} selectedId={initial['selectedId']!r}")
            expect(page, checks, "initial profile is ordinary audio with no explicit source",
                   (initial["profile"] or {}).get("audioResponse") == "rhythm"
                   and (initial["profile"] or {}).get("audioSourceExplicit") is False
                   and initial["scope"] == "process",
                   f"profile={initial['profile']} scope={initial['scope']!r}")
            wait_js(page, f"() => Array.from(document.querySelector('#setupAudioProcess')?.options ?? []).some(o => o.value === {js(STEAM_ID)})",
                    "Steam process appears in the implicit process list")
            before = ui_snapshot(page)
            expect(page, checks, "implicit process mode offers Steam but does not preselect it",
                   before["processValue"] == ""
                   and any("steam.exe" in (item[1] or "") for item in before["processOptions"])
                   and before["processRowHidden"] is False
                   and before["startDisabled"] is True,
                   f"processValue={before['processValue']!r} processOptions={before['processOptions']!r} "
                   f"startDisabled={before['startDisabled']!r}")
            page.locator("#setupSystemAudio").check()
            wait_js(page, "async () => { const { state } = await import('/state.js'); "
                    "return state.profile?.audioSourceExplicit === true; }",
                    "all-computer audio is explicitly selected through the page")
            wait_js(page, "async () => { const { state } = await import('/state.js'); "
                    "const sv = await import('/session-view.js'); "
                    "return state.profile?.audioSourceExplicit === true && sv.audioSourceScope() === 'system'; }",
                    "explicit all-computer audio resolves to the system scope, not process")
            wait_js(page, "() => { const row = document.getElementById('setupPlaybackEndpointRow'); "
                    "return !!row && !row.hidden; }",
                    "playback endpoint selector row is visible")
            wait_js(page, f"() => Array.from(document.querySelector('#setupPlaybackEndpoint')?.options ?? []).some(o => o.value === {js(HEADPHONE_ID)})",
                    "render-formats mock endpoints are loaded into the page selector")
            wait_js(page, f"() => document.getElementById('setupPlayback')?.value === {js(SPEAKER_NAME)}",
                    "default playback is shown before selecting the headphone")
            selected_default = state_snapshot(page)
            ui_default = ui_snapshot(page)
            expect(page, checks, "explicit all-computer mode uses the default playback until the user chooses",
                   selected_default["defaultPlayback"] == SPEAKER_NAME
                   and selected_default["selection"] is None
                   and ui_default["endpointValue"] == ""
                   and ui_default["processRowHidden"] is True
                   and selected_default["audioProcessId"] == "",
                   f"defaultPlayback={selected_default['defaultPlayback']!r} selection={selected_default['selection']!r} "
                   f"endpointValue={ui_default['endpointValue']!r} processRowHidden={ui_default['processRowHidden']!r}")
            page.locator("#setupPlaybackEndpoint").select_option(HEADPHONE_ID)
            wait_js(page, f"async () => {{ const {{ state }} = await import('/state.js'); "
                    f"return state.playbackEndpointSelection?.id === {js(HEADPHONE_ID)}; }}",
                    "headphone endpoint selection is stored")
            wait_js(page, f"() => document.getElementById('setupPlayback')?.value === {js(HEADPHONE_NAME)}",
                    "selected non-default headphone is displayed as the playback device")
            chosen = state_snapshot(page)
            ui_chosen = ui_snapshot(page)
            expect(page, checks, "non-default headphone is chosen instead of the default or Steam process",
                   (chosen["selection"] or {}).get("id") == HEADPHONE_ID
                   and chosen["playbackEndpointTarget"] == HEADPHONE_ID
                   and chosen["defaultPlayback"] == SPEAKER_NAME
                   and HEADPHONE_ID != SPEAKER_ID
                   and chosen["audioProcessId"] == ""
                   and ui_chosen["endpointValue"] == HEADPHONE_ID
                   and ui_chosen["playback"] == HEADPHONE_NAME
                   and not any(item[0] == STEAM_ID or "steam.exe" in (item[1] or "")
                               for item in ui_chosen["endpointOptions"]),
                   f"selection={chosen['selection']!r} defaultPlayback={chosen['defaultPlayback']!r} "
                   f"endpointOptions={ui_chosen['endpointOptions']!r}")
            expect(page, checks, "start is enabled for the explicit all-computer audio with the headphone",
                   ui_chosen["startDisabled"] is False and "开始全电脑音频" in (ui_chosen["startLabel"] or "")
                   and chosen["sourceTargetBlocked"] is False,
                   f"startDisabled={ui_chosen['startDisabled']!r} startLabel={ui_chosen['startLabel']!r} "
                   f"sourceTargetBlocked={chosen['sourceTargetBlocked']!r}")
            if evidence_dir:
                page.screenshot(path=str(evidence_dir / "01-headphone-selected.png"))
            # The quick game selector is part of the professional view; the basic
            # view intentionally hides it. Apply through that real customer path.
            page.locator("#proView").click()
            wait_js(page, "() => { const quick = document.getElementById('gameQuick'); "
                    "return !!quick && !quick.hidden && quick.getClientRects().length > 0; }",
                    "professional view exposes the game quick selector")
            wait_js(page, f"() => Array.from(document.querySelector('#quickMix')?.options ?? []).some(o => o.value === {js(GAME_ID)})",
                    "game quick selector contains the concrete adaptive game")
            page.locator("#quickMix").select_option(GAME_ID)
            wait_js(page, "() => !document.getElementById('applyQuickMix')?.disabled",
                    "apply game button is enabled")
            page.locator("#applyQuickMix").click()
            wait_js(page, f"async () => {{ const {{ state }} = await import('/state.js'); "
                    f"return state.profile?.gamePreset === {js(GAME_ID)} && !state.saving; }}",
                    "adaptive concrete game was applied")
            applied = state_snapshot(page)
            ui_applied = ui_snapshot(page)
            expect(page, checks, "adaptive concrete game keeps the explicit all-computer source",
                   (applied["profile"] or {}).get("gamePreset") == GAME_ID
                   and (applied["profile"] or {}).get("audioResponse") == "adaptive"
                   and (applied["profile"] or {}).get("audioSourceExplicit") is True
                   and (applied["profile"] or {}).get("sourceMode") == "custom"
                   and applied["scope"] == "system"
                   and applied["usesGameAudio"] is False
                   and applied["usesExplicitPlaybackEndpoint"] is True
                   and applied["audioProcessId"] == "",
                   f"profile={applied['profile']} scope={applied['scope']!r} "
                   f"usesGameAudio={applied['usesGameAudio']!r} audioProcessId={applied['audioProcessId']!r}")
            expect(page, checks, "after applying the game the headphone endpoint is still visible and selected",
                   (applied["selection"] or {}).get("id") == HEADPHONE_ID
                   and applied["playbackEndpointTarget"] == HEADPHONE_ID
                   and ui_applied["endpointRowHidden"] is False
                   and ui_applied["endpointValue"] == HEADPHONE_ID
                   and ui_applied["playback"] == HEADPHONE_NAME
                   and ui_applied["playbackLabel"] == "播放设备"
                   and ui_applied["processRowHidden"] is True
                   and applied["audioProcessId"] == "",
                   f"selection={applied['selection']!r} endpointTarget={applied['playbackEndpointTarget']!r} "
                   f"endpointRowHidden={ui_applied['endpointRowHidden']!r} endpointValue={ui_applied['endpointValue']!r} "
                   f"playback={ui_applied['playback']!r} playbackLabel={ui_applied['playbackLabel']!r} "
                   f"processRowHidden={ui_applied['processRowHidden']!r}")
            expect(page, checks, "game apply toast confirms the selected all-computer source is kept",
                   "保留已选择的全电脑声音" in (ui_applied["toast"] or "")
                   and "不会改为进程" in (ui_applied["toast"] or ""),
                   f"toast={ui_applied['toast']!r}")
            if evidence_dir:
                page.screenshot(path=str(evidence_dir / "02-game-applied.png"))
            page.locator("#basicView").click()
            wait_js(page, "() => { const b = document.getElementById('basicSave'); "
                    "return !!b && !b.hidden && !b.disabled; }",
                    "basic save button is enabled")
            page.locator("#basicSave").click()
            wait_js(page, "async () => { const { state } = await import('/state.js'); "
                    "return !state.saving && !state.dirty.has('audio'); }",
                    "profile save completed")
            wait_js(page, f"async () => {{ const {{ state }} = await import('/state.js'); "
                    f"const sv = await import('/session-view.js'); return !state.playbackEndpointsLoading "
                    f"&& sv.playbackEndpointTarget()?.id === {js(HEADPHONE_ID)}; }}",
                    "headphone endpoint remains selected after saving")
            saved = state_snapshot(page)
            ui_saved = ui_snapshot(page)
            save_writes = [w for w in fixture.writes if w["path"] == "/api/devices/s6-fixture/profile"]
            expect(page, checks, "save sends one profile write with explicit all-computer audio and the game",
                   len(fixture.writes) == 1 and len(save_writes) == 1
                   and save_writes[0]["method"] == "PUT"
                   and save_writes[0]["ifMatch"] == '"s6-profile"'
                   and save_writes[0]["body"]["audioSourceExplicit"] is True
                   and save_writes[0]["body"]["gamePreset"] == GAME_ID
                   and save_writes[0]["body"]["audioResponse"] == "adaptive"
                   and save_writes[0]["body"]["sourceMode"] == "custom",
                   f"writes={fixture.writes!r}")
            expect(page, checks, "saved profile still shows the selected headphone endpoint",
                   (saved["selection"] or {}).get("id") == HEADPHONE_ID
                   and saved["playbackEndpointTarget"] == HEADPHONE_ID
                   and ui_saved["endpointRowHidden"] is False
                   and ui_saved["endpointValue"] == HEADPHONE_ID
                   and ui_saved["playback"] == HEADPHONE_NAME,
                   f"selection={saved['selection']!r} endpointTarget={saved['playbackEndpointTarget']!r} "
                   f"endpointRowHidden={ui_saved['endpointRowHidden']!r} endpointValue={ui_saved['endpointValue']!r} "
                   f"playback={ui_saved['playback']!r}")
            if evidence_dir:
                page.screenshot(path=str(evidence_dir / "03-saved.png"))
            wait_js(page, "() => { const b = document.getElementById('sessionButton'); "
                    "return !!b && !b.disabled && b.textContent.includes('开始全电脑音频'); }",
                    "start button is enabled for the chosen explicit endpoint")
            page.locator("#sessionButton").click()
            wait_js(page, "async () => { const { state } = await import('/state.js'); "
                    "return state.session?.state === 'starting' && state.session?.workerActive === true; }",
                    "mock session is starting before the worker reports the endpoint")
            starting = state_snapshot(page)
            ui_starting = ui_snapshot(page)
            expect(page, checks, "while starting the selected headphone stays visible and is not labeled as a process",
                   ui_starting["playback"] == HEADPHONE_NAME
                   and ui_starting["playbackLabel"] == "播放设备"
                   and ui_starting["processRowHidden"] is True
                   and starting["audioProcessId"] == ""
                   and (starting["session"] or {}).get("state") == "starting",
                   f"startingUI={ui_starting!r} session={(starting['session'] or {}).get('state')!r}")
            expect(page, checks, "while starting the hint waits for the selected headphone instead of claiming the Windows default",
                   "等待所选播放设备" in (ui_starting["hint"] or "")
                   and "Windows 默认播放设备" not in (ui_starting["hint"] or "")
                   and "会话正在使用的播放设备" not in (ui_starting["hint"] or ""),
                   f"startingHint={ui_starting['hint']!r}")
            wait_js(page, "async () => { const { state } = await import('/state.js'); "
                    "return state.session?.state === 'running' && state.activeDevice?.id === 's6-fixture'; }",
                    "mock session is running")
            started = state_snapshot(page)
            ui_started = ui_snapshot(page)
            start_writes = [w for w in fixture.writes if w["path"] == "/api/session/start"]
            expected_start = {"pid": "5173", "mode": "audio", "deviceId": "s6-fixture",
                              "audioSourceScope": "system", "audioEndpointId": HEADPHONE_ID}
            expect(page, checks, "start sends exactly audioEndpointId plus system scope and no process",
                   len(fixture.writes) == 2 and len(start_writes) == 1
                   and start_writes[0]["method"] == "POST"
                   and start_writes[0]["ifMatch"] == '"s6-profile-saved"'
                   and start_writes[0]["body"] == expected_start
                   and "audioProcessId" not in start_writes[0]["body"]
                   and start_writes[0]["body"]["audioEndpointId"] == HEADPHONE_ID
                   and start_writes[0]["body"]["audioEndpointId"] != STEAM_ID,
                   f"startWrites={start_writes!r} expected={expected_start!r}")
            expect(page, checks, "while running the headphone endpoint remains visible and no process is used",
                   (started["session"] or {}).get("playbackEndpointName") == HEADPHONE_NAME
                   and (started["session"] or {}).get("playbackEndpoint") == HEADPHONE_ID
                   and (started["session"] or {}).get("audioSourceScope") == "system"
                   and started["audioProcessId"] == ""
                   and ui_started["playback"] == HEADPHONE_NAME
                   and ui_started["playbackLabel"] == "播放设备"
                   and ui_started["processRowHidden"] is True
                   and ui_started["topbarStopHidden"] is False,
                   f"session={started['session']!r} playback={ui_started['playback']!r} "
                   f"playbackLabel={ui_started['playbackLabel']!r} "
                   f"processRowHidden={ui_started['processRowHidden']!r} audioProcessId={started['audioProcessId']!r}")
            expect(page, checks, "once the worker reports the endpoint the hint names the endpoint in use",
                   ui_started["hint"] == "会话正在使用的播放设备",
                   f"runningHint={ui_started['hint']!r}")
            if evidence_dir:
                page.screenshot(path=str(evidence_dir / "04-running.png"))
            session_id = (started["session"] or {}).get("sessionId")
            page.locator("#topbarStop").click()
            wait_js(page, "async () => { const { state } = await import('/state.js'); "
                    "return state.session?.state === 'stopped' && !state.session.running; }",
                    "mock session stopped")
            stop_writes = [w for w in fixture.writes if w["path"] == "/api/session/stop"]
            expect(page, checks, "stop targets only the mock session ID",
                   len(fixture.writes) == 3 and len(stop_writes) == 1
                   and stop_writes[0]["body"] == {"sessionId": session_id},
                   f"writes={fixture.writes!r}")
            wait_js(page, f"async () => {{ const {{ state }} = await import('/state.js'); "
                    f"return state.session?.state === 'stopped' && !state.playbackEndpointsLoading "
                    f"&& state.playbackEndpointSelection?.id === {js(HEADPHONE_ID)}; }}",
                    "headphone selection persists after stopping")
            wait_js(page, "() => { const row = document.getElementById('setupPlaybackEndpointRow'); "
                    "return !!row && !row.hidden; }",
                    "endpoint selector is visible again after stopping")
            stopped = state_snapshot(page)
            ui_stopped = ui_snapshot(page)
            expect(page, checks, "after stopping the headphone endpoint is still selected and displayed",
                   (stopped["selection"] or {}).get("id") == HEADPHONE_ID
                   and ui_stopped["endpointValue"] == HEADPHONE_ID
                   and ui_stopped["playback"] == HEADPHONE_NAME,
                   f"selection={stopped['selection']!r} endpointValue={ui_stopped['endpointValue']!r} "
                   f"playback={ui_stopped['playback']!r}")
            fixture.endpoints = [item for item in fixture.endpoints if item["id"] != HEADPHONE_ID]
            page.locator("#setupPlaybackEndpointRefresh").click()
            wait_js(page, f"async () => {{ const {{ state }} = await import('/state.js'); "
                    f"return !state.playbackEndpointsLoading && state.playbackEndpointsLoaded "
                    f"&& !state.playbackEndpoints.some(e => e.id === {js(HEADPHONE_ID)}); }}",
                    "endpoint list refreshed without the headphone")
            wait_js(page, "() => document.getElementById('setupPlaybackHint')?.textContent.includes('不会回退')",
                    "removed endpoint reports that it will not fall back")
            wait_js(page, f"() => Array.from(document.querySelector('#setupPlaybackEndpoint')?.options ?? []).some(o => o.value === {js(HEADPHONE_ID)} && o.textContent.includes('不可用'))",
                    "removed endpoint is retained as an unavailable option")
            removed = state_snapshot(page)
            ui_removed = ui_snapshot(page)
            expect(page, checks, "removed headphone is retained, not replaced by the default or Steam",
                   (removed["selection"] or {}).get("id") == HEADPHONE_ID
                   and removed["playbackEndpointTarget"] is None
                   and not any(item["id"] == HEADPHONE_ID for item in removed["endpoints"])
                   and removed["scope"] == "system"
                   and removed["usesExplicitPlaybackEndpoint"] is True
                   and removed["playbackEndpointBlocked"] is True
                   and removed["sourceTargetBlocked"] is True
                   and removed["audioProcessId"] == ""
                   and removed["defaultPlayback"] == SPEAKER_NAME,
                   f"selection={removed['selection']!r} endpointTarget={removed['playbackEndpointTarget']!r} "
                   f"endpoints={removed['endpoints']!r} scope={removed['scope']!r} "
                   f"blocked={removed['playbackEndpointBlocked']!r} sourceBlocked={removed['sourceTargetBlocked']!r} "
                   f"audioProcessId={removed['audioProcessId']!r}")
            expect(page, checks, "removed endpoint UI shows unavailable and blocks start without fallback",
                   ui_removed["endpointRowHidden"] is False
                   and ui_removed["endpointValue"] == HEADPHONE_ID
                   and any(item[0] == HEADPHONE_ID and "不可用" in (item[1] or "")
                           and "不会回退" in (item[1] or "") for item in ui_removed["endpointOptions"])
                   and "所选播放设备不可用" in (ui_removed["hint"] or "")
                   and "不会回退" in (ui_removed["hint"] or "")
                   and ui_removed["playback"] == "所选播放设备不可用"
                   and ui_removed["playback"] != SPEAKER_NAME
                   and ui_removed["playback"] != HEADPHONE_NAME
                   and ui_removed["playbackLabel"] == "播放设备"
                   and ui_removed["processRowHidden"] is True
                   and ui_removed["startDisabled"] is True,
                   f"endpointRowHidden={ui_removed['endpointRowHidden']!r} endpointValue={ui_removed['endpointValue']!r} "
                   f"endpointOptions={ui_removed['endpointOptions']!r} hint={ui_removed['hint']!r} "
                   f"playback={ui_removed['playback']!r} playbackLabel={ui_removed['playbackLabel']!r} "
                   f"processRowHidden={ui_removed['processRowHidden']!r} startDisabled={ui_removed['startDisabled']!r}")
            page.wait_for_timeout(350)
            after = state_snapshot(page)
            ui_after = ui_snapshot(page)
            expect(page, checks, "removed endpoint still does not fall back after the next status poll",
                   (after["selection"] or {}).get("id") == HEADPHONE_ID
                   and after["playbackEndpointTarget"] is None
                   and after["audioProcessId"] == ""
                   and ui_after["endpointValue"] == HEADPHONE_ID
                   and ui_after["playback"] == "所选播放设备不可用"
                   and ui_after["startDisabled"] is True,
                   f"selection={after['selection']!r} endpointValue={ui_after['endpointValue']!r} "
                   f"playback={ui_after['playback']!r} startDisabled={ui_after['startDisabled']!r}")
            expect(page, checks, "no start was attempted after the endpoint was removed",
                   len([w for w in fixture.writes if w["path"] == "/api/session/start"]) == 1,
                   f"writes={fixture.writes!r}")
            expect(page, checks, "only the expected profile, start and stop writes occurred",
                   [w["path"] for w in fixture.writes] == [
                       "/api/devices/s6-fixture/profile", "/api/session/start", "/api/session/stop"],
                   f"writes={fixture.writes!r}")
            expect(page, checks, "no unexpected API or asset request escaped the strict mock",
                   not fixture.errors, f"errors={fixture.errors!r}")
            expect(page, checks, "no browser console errors, page errors or HTTP errors occurred",
                   not browser_log, f"browserLog={browser_log!r}")
            if evidence_dir:
                page.screenshot(path=str(evidence_dir / "05-endpoint-removed.png"))
            evidence = {
                "webRoot": str(web_root),
                "assetHashes": asset_hashes,
                "startPayload": start_writes[0]["body"],
                "startIfMatch": start_writes[0]["ifMatch"],
                "startingPlayback": ui_starting["playback"],
                "startingHint": ui_starting["hint"],
                "savePayload": save_writes[0]["body"],
                "saveIfMatch": save_writes[0]["ifMatch"],
                "writes": fixture.writes,
                "dialogs": dialogs,
                "checks": checks,
                "endpointRemoval": {
                    "selection": removed["selection"],
                    "endpointOptions": ui_removed["endpointOptions"],
                    "hint": ui_removed["hint"],
                    "playback": ui_removed["playback"],
                    "startDisabled": ui_removed["startDisabled"],
                    "defaultPlayback": removed["defaultPlayback"],
                    "audioProcessId": removed["audioProcessId"],
                },
            }
            if evidence_dir:
                (evidence_dir / "result.json").write_text(
                    json.dumps(evidence, ensure_ascii=False, indent=2), encoding="utf-8")
            print("PASS:", len(checks), "checks; S6 explicit all-computer endpoint flow")
            print("webRoot:", web_root)
            print("assetHashes:", json.dumps(asset_hashes, ensure_ascii=False))
            print("startPayload:", json.dumps(start_writes[0]["body"], ensure_ascii=False))
            print("endpointRemoval:", json.dumps(evidence["endpointRemoval"], ensure_ascii=False))
            if evidence_dir:
                print("evidence:", evidence_dir)
        finally:
            browser.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--web-root", type=Path, default=DEFAULT_WEB,
                        help="wwwroot to serve; defaults to the current real wwwroot")
    parser.add_argument("--evidence-dir", type=Path, default=None,
                        help="optional ignored artifacts directory for screenshots and result.json")
    args = parser.parse_args()
    web_root = args.web_root.resolve()
    if not (web_root / "index.html").is_file():
        raise SystemExit(f"not a wwwroot: {web_root}")
    run(web_root, args.evidence_dir.resolve() if args.evidence_dir else None)


if __name__ == "__main__":
    main()
