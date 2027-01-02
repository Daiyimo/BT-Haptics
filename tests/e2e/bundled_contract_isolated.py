#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Actual bundled player contract; every browser API and driver download is synthetic.

The launcher uses an isolated ordinary Temp data directory with keepAwake=false.
The only real APIs invoked are GET /api/session and explicitly malformed/empty
receiver and idle-stop requests whose guards precede scanning, capture and output.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import urllib.error
import urllib.request
from urllib.parse import unquote, urlsplit

import webui_e2e as ui

sys.path.insert(0, str(ui.ROOT / "tools"))
import verify_local_launcher as launch

PHOTO_HASH = "923464e07dabe43a2feb8b2606337b5a5968b4562b69f3a2730066e6fcf4f320"


def receiver_fixture(variant):
    code = """import {apexMapped,deviceFor} from './tests/web/hardware-capabilities-fixtures.mjs';
const variant=process.argv[1];
const d=deviceFor(apexMapped({group:'IG_01'}),{id:'a'.repeat(64),settingsKey:'fixture',name:'APEX5 synthetic',
directGripCandidate:false,gripContinuous:variant==='daily',transport:'receiver',
receiverGrip:{version:1,route:'receiverGripValidationV1',identityCandidate:true,
shortPulseEvidence:'type128-fw7.0.4.5-left-right-stopped',continuousVerified:false,
labAvailable:variant==='lab',maxLevel:26,maxSeconds:30},
flydigiDiagnostics:{usbEnumerationComplete:true,usbParentCount:1,mi00Count:1,igCount:1,usbIgCount:1,ffa0Collections:1,
wiredUsbPresent:false,wirelessReceiverPresent:true,transport:'receiver',interfaceGroup:'IG_01'}});
if(variant==='daily') d.receiverProcessGrip={version:1,route:'receiverProcessV1',candidate:true,transport:'receiver',
source:'process',bindingRevision:'C'.repeat(64),maxLevel:26,maxSeconds:900,requiresFreshGesture:true,
sampleEvidence:'rc24-30s-process-left-right-stop',dailyVerified:false};
console.log(JSON.stringify(d));"""
    return json.loads(subprocess.check_output(["node", "--input-type=module", "-e", code, variant],
                                             cwd=ui.ROOT, encoding="utf8"))


class MockBrowser:
    """No fallback from an intercepted control request to the running service."""
    def __init__(self, browser, base, variant):
        self.browser = browser
        self.base = base
        self.variant = variant
        self.scan = {"devices": [], "issue": None}
        self.status = {"version": "fixture", "build": "fixture", "session": {
            "state": "stopped", "running": False, "workerActive": False, "sessionId": None},
            "drivers": {}, "activeDevice": None, "inputRates": [], "keepAwake": {"enabled": False, "responding": False}}
        self.profile = {"sourceMode": "custom", "audioResponse": "continuous",
                        "flydigiInputSource": "process", "audioSourceExplicit": False,
                        "grip": True, "audioGrip": True, "shoulder": False, "trigger": False,
                        "gripGain": 50, "gripThreshold": 5, "channels": [None] * 6, "effects": {},
                        "adaptiveTriggers": False, "adaptiveResistance": False}
        self.calls = []
        self.escaped = []
        self.grant = {"confirmation": "00000000-0000-4000-8000-1234567890ab",
                      "expiresInSeconds": 30, "maxLevel": 26, "maxSeconds": 900}

    def new_context(self, **kw):
        context = self.browser.new_context(service_workers="block", **kw)
        context.add_init_script("navigator.getGamepads=()=>[]")
        context.route("**/*", self.route)
        return context

    def new_page(self, **kw):
        return self.new_context(**kw).new_page()

    def route(self, route):
        req = route.request
        parsed = urlsplit(req.url)
        p = unquote(parsed.path)
        if f"{parsed.scheme}://{parsed.netloc}" != self.base:
            self.escaped.append("blocked outside URL")
            return route.abort()
        if not p.startswith("/api/"):
            # Only actual local read-only embedded assets reach the launcher.
            if req.method == "GET" and (p in ("/", "/release", "/release/") or
                    re.fullmatch(r"/[a-zA-Z0-9_.-]+\.(?:js|css|png|ico|svg)", p)):
                return route.continue_()
            self.escaped.append("blocked asset or mutation " + p)
            return route.abort()
        if req.method != "GET":
            self.calls.append((p, req.post_data_json))
            if self.variant == "daily" and req.method == "POST" and p == "/api/session/receiver-process/prepare":
                obj = self.grant
            elif self.variant == "daily" and req.method == "POST" and p == "/api/session/start":
                obj = {"state": "running"}
                self.status["session"].update(state="running", running=True, workerActive=True,
                    sessionId="11111111-1111-4111-8111-111111111111", receiverProcess=True, receiverMaxSeconds=900,
                    receiverRemainingSeconds=899, engine="Flydigi direct grip", directGripMaxLevel=26)
                self.status["activeDevice"] = self.scan["devices"][0]
            elif self.variant == "daily" and req.method == "POST" and p == "/api/session/stop":
                session = self.status["session"]
                if not isinstance(req.post_data_json, dict) or not req.post_data_json.get("sessionId"):
                    return route.fulfill(status=400, json={"error": "missing session ID"})
                if req.post_data_json != {"sessionId": session["sessionId"]} or not session["workerActive"]:
                    return route.fulfill(status=409, json={"error": "stale session ID"})
                session.update(state="stopped", running=False, workerActive=False,
                               sessionId=None, receiverRemainingSeconds=0, directGripClear="no-output")
                self.status["activeDevice"] = None
                obj = session
            elif self.variant == "daily" and req.method == "POST" and p == "/api/session/receiver-process/cancel":
                obj = {"cancelled": True}
            # UI may save the synthetic profile before explicit start.
            elif self.variant == "daily" and req.method == "PUT" and p.endswith("/profile"):
                self.profile = req.post_data_json
                obj = self.profile
            else:
                self.escaped.append("unexpected API write " + p)
                return route.abort()
        elif p == "/api/devices":
            obj = self.scan
        elif p == "/api/status":
            obj = self.status
        elif p == "/api/session":
            obj = self.status["session"]
        elif p == "/api/options":
            obj = {"startAtLogin": False, "keepAwake": False}
        elif p == "/api/audio/processes":
            obj = [{"id": "111:222", "pid": 111, "name": "Synthetic player"}] if self.variant != "ordinary" else []
        elif p == "/api/audio/default-playback":
            obj = {"name": "fixture"}
        elif p in ("/api/audio/rear-endpoints", "/api/audio/render-formats"):
            obj = []
        elif p == "/api/games/running":
            obj = {"matches": [], "complete": True, "catalogCount": 0}
        elif p == "/api/games/flydigi-catalog":
            obj = {"games": [], "evidence": "catalog-metadata-only"}
        elif p == "/api/apex-provider/status":
            obj = {"phase": "idle", "active": False}
        elif p.endswith("/profile"):
            obj = self.profile
        elif p.endswith("/presets"):
            obj = []
        elif p.endswith("/dualsense"):
            obj = {"gains": [65] * 4, "enabled": [True] * 4}
        elif p.endswith("/report-rate"):
            obj = {"supported": False}
        elif p == "/api/drivers":
            obj = {}
        else:
            self.escaped.append("unexpected API read " + p)
            return route.abort()
        return route.fulfill(json=obj, headers={"ETag": '"fixture"'})


def isolation_recovery_view(browser, page, check):
    # Only the injected synthetic status is involved; never read a local
    # isolation journal or invoke a recovery program. A rejected status poll
    # is simulated before fetch reaches the network, avoiding real API errors.
    calls_before = list(browser.calls)
    reason = "本次启动时的自动恢复结果：隔离记录未通过校验。"
    hint = "启动时桥接构建不同。请使用开启隔离时的原构建；即使版本号相同也可能不同。"
    browser.status["isolationRecovery"] = {"reason": reason, "buildHint": hint}
    panel = page.locator("#isolationRecovery")
    ui.wait_until(page, """()=>!document.getElementById('isolationRecovery').hidden &&
      document.getElementById('isolationRecoveryReason').textContent===%s &&
      document.getElementById('isolationRecoveryBuild').textContent===%s"""
      % (json.dumps(reason,ensure_ascii=False),json.dumps(hint,ensure_ascii=False)))
    text = panel.inner_text()
    visible = panel.is_visible() and all(word in text for word in
        ("上次的手柄隔离恢复尚未确认", "原构建", "前 32 位", "--recover-isolation", "isolation.json.bak", "阻止")) and not panel.locator("button").count()
    page.evaluate("""()=>{window.__bthRecoveryOriginalFetch=window.fetch;
      window.fetch=function(input,...args){
        const path=new URL(typeof input==='string'||input instanceof URL?input:input.url,location.href).pathname;
        if(path==='/api/status')return Promise.reject(new Error('synthetic status disconnect'));
        return window.__bthRecoveryOriginalFetch.call(this,input,...args);
      };}""")
    try:
        ui.wait_until(page, """async()=>{const {state}=await import('/state.js');return state.serviceDisconnected}""")
        # Even when a hypothetical later status would have cleared the banner,
        # it is not authoritative while the actual poll is disconnected.
        browser.status["isolationRecovery"] = None
        retained = panel.is_visible() and page.locator("#isolationRecoveryReason").inner_text()==reason and page.locator("#isolationRecoveryBuild").inner_text()==hint
    finally:
        page.evaluate("""()=>{window.fetch=window.__bthRecoveryOriginalFetch;delete window.__bthRecoveryOriginalFetch;}""")
    ui.wait_until(page, """async()=>{const {state}=await import('/state.js');return !state.serviceDisconnected &&
       document.getElementById('isolationRecovery').hidden &&
       document.getElementById('isolationRecoveryReason').textContent==='' &&
       document.getElementById('isolationRecoveryBuild').textContent===''}""")
    check("isolation recovery notice survives simulated disconnect and only fresh status dismisses it",
          visible and retained and panel.is_hidden() and browser.calls==calls_before)


def ordinary_views(browser, base, token, check, issues, out, photo):
    ui.check_apex5_mapped_ui(browser, base, token, check, issues, out, photo, "IG_02", False)
    ui.check_apex5_mapped_ui(browser, base, token, check, issues, out, photo, "IG_00", True)
    ui.check_kp50_artwork_matrix(browser, base, token, check, issues, out)
    ctx = browser.new_context(viewport={"width": 1440, "height": 1000})
    page = ctx.new_page()
    ui.attach(page, issues, demo_scan=False)
    page.goto(base + "/release/#bth-token=" + token, wait_until="domcontentloaded")
    ui.wait_until(page, "document.querySelector('#saveState').textContent.includes('仅供演示') && document.querySelector('#deviceCount').textContent.trim() === '0 台'")
    check("first launch focuses tutorial over basic controls", page.locator("#quickGuide").is_visible()
          and page.evaluate("document.activeElement.id === 'guideNext'") and not page.locator("#tuning").is_visible())
    for _ in range(3):
        page.locator("#guideNext").click()
    ui.wait_until(page, "localStorage.getItem('bth-guide-seen') === '1'")
    page.reload()
    ui.wait_until(page, "document.querySelector('#saveState').textContent.includes('仅供演示')")
    check("reload defaults to basic and remembers guide", not page.locator("#quickGuide").is_visible()
          and page.locator("#basicPanel").is_visible() and not page.locator("#audioPanels").is_visible()
          and page.locator(".project-link").get_attribute("href") == "https://github.com/Daiyimo/BT-Haptics")
    isolation_recovery_view(browser, page, check)
    page.locator("#proView").click()
    previous_response = page.locator("#audioResponse").input_value()
    page.locator("[data-response=adaptive]").click()
    page.locator("[data-response=forza]").click()
    ui.check_fh5_idle_telemetry(page, check)
    page.locator("#audioResponse").select_option(previous_response)
    page.locator("#basicView").click()
    tray = (ui.ROOT / "src/BT-Haptics.Web/tray.ico").read_bytes()
    icons = [page.request.get(base + path) for path in ("/app-icon.ico", "/favicon.ico", "/favicon.svg")]
    check("legacy favicon URL also serves the launcher icon",
          all(icon.status == 200 and icon.headers.get("content-type") == "image/x-icon" and icon.body() == tray
              for icon in icons)
          and all(page.request.get(base + path).status == 404 for path in ("/public-pad.svg", "/flydigi-apex5-generic.svg"))
          and page.locator("link[rel=icon]").count() == 1
          and page.locator("link[rel=icon]").get_attribute("href") == "/app-icon.ico")
    # Real driver link attributes and browser attachment handling; no internet.
    page.locator("[data-nav][data-route=drivers]:visible").first.click()
    downloads = page.locator("#dsDriverDownloads")
    check("DS5 settings expose both direct downloads", downloads.is_visible() and downloads.locator("a[download]").count() == 2)
    for project, repo, tag, file in (("usbip-win2", "vadimgrn/usbip-win2", "v.0.9.8.1", "USBip-0.9.8.1-x64.exe"),
                                     ("HidHide", "nefarius/HidHide", "v1.5.230.0", "HidHide_1.5.230_x64.exe")):
        release = f"https://github.com/{repo}/releases"
        url = f"{release}/download/{tag}/{file}"
        link = downloads.get_by_role("link", name=re.compile(f"^下载 {project} "))
        check(project + " official attachment URL", link.get_attribute("href") == url and link.get_attribute("target") is None)
        page.route(url, lambda r: r.fulfill(status=200, body="synthetic attachment",
                   headers={"Content-Type": "application/octet-stream", "Content-Disposition": f'attachment; filename="{file}"'}))
        original = page.url
        with page.expect_download() as event:
            link.click()
        download = event.value
        check(project + " triggers an attachment without leaving settings", download.suggested_filename == file and page.url == original)
        download.cancel()
        page.unroute(url)
    page.locator("[data-nav][data-route=gamepad-test]:visible").first.click()
    ui.wait_until(page, "document.querySelector('#testController').innerHTML.includes('/kunpeng706d.png')")
    check("empty native preview is explicitly disconnected and unlit", page.evaluate("""() =>
      document.getElementById('testDeviceName').textContent === '北通鲲鹏70 6D · 未连接预览／默认示意'
      && document.getElementById('testConnectionState').textContent==='未连接预览'
      && document.getElementById('testMapping').textContent==='未连接预览'
      && document.querySelectorAll('#testController .test-native-art .pressed,#testController .test-native-art .tested,#testController .test-native-extra .pressed,#testController .test-native-extra .tested').length===0
      && [...document.querySelectorAll('[data-native-motor],[data-test-rumble]')].every(n=>n.disabled)"""))
    page.locator('button[data-test-mode="dualsense"]').click()
    art = page.locator("#testController .test-ds-photo image")
    art.wait_for(state="visible")
    check("DS5 test diagram keeps the PS5 image on the actual SVG", art.get_attribute("href") == "/ps5.png"
          and ui.image_dimensions(page, "/ps5.png")[0] > 0)
    page.locator("[data-nav][data-route=workspace]:visible").first.click()
    # The CI step exports BT_HAPTICS_E2E_DEMO=1 for this whole step. The generic
    # attach() helper would then add another empty-scan route on this same
    # context, registered later and shadowing the isolated fixture. Prove the
    # fixture is authoritative before relying on its issue/device transitions.
    browser.scan["issue"] = "隔离扫描夹具：接收器待唤醒。"
    ui.wait_until(page, "document.querySelector('#deviceDetails').textContent.includes('隔离扫描夹具')")
    check("isolated device scan fixture remains authoritative under the generic demo override",
          "隔离扫描夹具" in page.locator("#deviceDetails").text_content()
          and "隔离扫描夹具" in page.locator("#deviceList").text_content()
          and page.locator("#deviceCount").inner_text().strip() == "0 台")
    browser.scan["issue"] = None
    ui.wait_until(page, "document.querySelector('#deviceDetails').textContent === '接上手柄或接收器后，点击刷新检测。'")
    browser.scan["issue"] = "已检测到 USB 接收器。请按 Home 键唤醒手柄，再刷新设备列表。"
    ui.wait_until(page, "document.querySelector('#deviceDetails').textContent.includes('Home')")
    check("standby receiver does not imply a connected controller", page.locator("#setupDevice").is_disabled()
          and page.locator("#setupDevice option").inner_text() == "暂无可用手柄"
          and "Home" in page.locator("#deviceList").text_content())
    # Render the exact DS screen-only lightbar contract from simulated
    # session state, without creating a bridge or HID handle.
    browser.status["session"].update(state="running", running=True, workerActive=True,
        sessionId="11111111-1111-4111-8111-111111111111", engine="DualSense 桥接",
        dualSenseStage="native-ready", lightbar={"state":"rgb","r":245,"g":72,"b":84})
    ui.wait_until(page, "document.querySelector('#dsLightbarText').textContent.includes('245,72,84')")
    preview = page.locator("#dsLightbar")
    check("DS preview shows three screen-only zones", preview.is_visible() and "仅屏幕" in preview.inner_text()
          and preview.locator("i").evaluate_all("els=>els.map(e=>getComputedStyle(e).backgroundColor)") == ["rgb(245, 72, 84)"] * 3)
    ctx.close()


def receiver_startup_views(browser, page, check, device):
    """Exercise the real packaged Web UI with inert simulated status phases only."""
    calls_before = list(browser.calls)
    browser.status["activeDevice"] = device
    scenario = dict(state="starting", running=False, workerActive=True,
                    sessionId="44444444-4444-4444-8444-444444444444",
                    engine="Flydigi direct grip", receiverProcess=browser.variant=="daily",
                    receiverValidation=browser.variant=="lab", directGripMaxLevel=26,
                    directGripClear="pending", audioSourceScope="process", receiverRemainingSeconds=None,
                    gripLeft=0, gripRight=0)
    def phase(name, message, remaining=None, terminal=False, expected=None):
        # The service never receives a start/stop or audio/physical request:
        # only the intercepted status response is changed.
        state = dict(scenario, receiverStartupPhase=name, receiverStartupRemainingMs=remaining,
                     message=message)
        if terminal:
            state.update(state="error", running=False, workerActive=False, sessionId=None,
                         directGripClear="no-output")
        browser.status["session"] = state
        if terminal:
            browser.status["activeDevice"] = None
        text = expected or message
        ui.wait_until(page, """async()=>{const {state}=await import('/state.js');
          const s=state.session; return s?.state===%s && s.receiverStartupPhase===%s
            && document.querySelector('#liveMessage').textContent===%s
            && document.querySelector('#setupPlaybackHint').textContent===%s}"""
            % tuple(json.dumps(v,ensure_ascii=False) for v in
                    (state["state"], name, text, text)))
        visible = page.locator("#setupPlaybackHint").is_visible()
        rendered = page.evaluate("""async()=>{const {state}=await import('/state.js');
          return {running:state.session.running,active:state.session.workerActive,
                  clear:state.session.directGripClear,chip:document.querySelector('#sessionChip').className}}""")
        return visible and rendered["running"] is False and rendered["clear"]==state["directGripClear"] and (
                not rendered["active"] and "error" in rendered["chip"] if terminal else
                rendered["active"] and "starting" in rendered["chip"]) and browser.calls==calls_before

    prepare = phase("source-prepare", "正在准备指定音源，还不需要移动摇杆。")
    mapped_prepare = phase("motion-prepare", "正在准备当前左摇杆活动确认，请稍候。")
    check("receiver startup preparation shows no premature movement prompt or output", prepare and mapped_prepare)
    check("receiver startup shows the actual three-second gesture window with remaining time",
          phase("motion-window", "现在反复转动左摇杆，不要固定在一个方向。", 2510,
                expected="现在反复转动左摇杆，不要固定在一个方向（剩余 2.5 秒）。"))
    check("receiver startup hides the movement instruction at the exact cutoff",
          phase("motion-window", "现在反复转动左摇杆，不要固定在一个方向。", 0,
                expected="本次左摇杆确认窗口已结束，正在等待核验结果。"))
    check("receiver startup displays UID revalidation without reporting Ready",
          phase("uid-after-motion", "正在核验同一实体手柄（UID）。"))
    error = "启动时接收器 UID 读取/写入超时，未确认实体手柄；不会自动重试。"
    check("receiver startup terminal no-output fault stays visible without claiming a clear receipt",
          phase("uid-after-motion", error, terminal=True) and
          error in page.locator("#setupPlaybackHint").inner_text() and
          "归零指令成功" not in page.locator("#liveMessage").inner_text())


def candidate_views(browser, base, token, check, issues):
    d = receiver_fixture(browser.variant)
    browser.scan["devices"] = [d]
    page = ui.new_page(browser, token, viewport={"width": 1440, "height": 1000})
    ui.attach(page, issues, demo_scan=False)
    page.goto(base + "/release/#workspace")
    ui.wait_until(page, "async()=>{const {state}=await import('/state.js');return state.selectedId==='aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'&&!state.loading}")
    caps = page.evaluate("""async()=>{const {state}=await import('/state.js');const {hardwareCapabilities}=await import('/hardware-capabilities.js');
                       return hardwareCapabilities(state.devices[0])}""")
    if browser.variant == "lab":
        check("lab candidate exposes experiment controls but no daily start", caps["receiverValidationAvailable"] and
              not caps["receiverProcessEligible"] and page.locator("#receiverValidation").is_visible() and
              page.locator("#sessionButton").is_disabled() and not browser.calls)
    else:
        process = page.locator("#setupAudioProcess")
        ui.wait_until(page, "Array.from(document.getElementById('setupAudioProcess').options).some(o=>o.value==='111:222')")
        check("daily candidate requires manually selected process", page.locator("#sessionButton").is_disabled() and not browser.calls)
        process.select_option("111:222")
        ui.wait_until(page, "!document.getElementById('sessionButton').disabled")
        check("daily candidate shows explicit process-only two-grip controls and fifteen-minute cap",
              caps["receiverProcessEligible"] and not caps["receiverValidationAvailable"] and not caps["directGripEligible"]
              and caps["counts"] == {"physical":4,"available":2,"maxChannels":2}
              and not caps["native"]["dualSense"] and not caps["triggers"]["gamePulseEnabled"] and not caps["hardwareVerified"]
              and "15分钟" in page.locator("#sessionButton").inner_text() and page.locator("#receiverValidation").is_hidden())
        page.locator("#sessionButton").click()
        ui.wait_until(page, "document.querySelector('#sessionChip').textContent.includes('14:59')")
        # Both operations were only synthetic browser responses, not real APIs.
        starts = [body for path, body in browser.calls if path=="/api/session/start"]
        prepares = [body for path, body in browser.calls if path=="/api/session/receiver-process/prepare"]
        check("daily candidate running view displays countdown and no force or DS output",
              len(prepares)==len(starts)==1 and starts[0]["audioProcessId"]=="111:222" and
              starts[0]["outputRoute"]=="receiverProcessV1" and starts[0]["receiverConfirmation"]==browser.grant["confirmation"]
              and page.locator("#playbackGain").is_disabled() and not caps["native"]["dualSense"] and not caps["triggers"]["gamePulseEnabled"]
              and "14:59" in page.locator("#sessionChip").inner_text())
        observed = browser.status["session"]["sessionId"]
        page.locator("#sessionButton").click()
        ui.wait_until(page, """async()=>{const {state}=await import('/state.js');
          return state.session?.state==='stopped'&&!state.session.workerActive&&!state.session.sessionId}""")
        stops = [body for path, body in browser.calls if path=="/api/session/stop"]
        check("daily candidate Stop sends exactly the current simulated session ID and leaves the session stopped",
              bool(observed) and stops == [{"sessionId": observed}] and
              len([body for path,body in browser.calls if path=="/api/session/start"]) == 1 and
              browser.status["session"]["state"] == "stopped" and not browser.status["session"]["workerActive"])
    receiver_startup_views(browser, page, check, d)
    isolation_recovery_view(browser, page, check)
    page.context.close()


def actual_routes(opener, base, token, variant, check):
    headers = {"X-BT-Haptics-Token":token,"X-BT-Haptics-Request":"1","Content-Type":"application/json"}
    def get_state():
        with opener.open(urllib.request.Request(base + "/api/session", headers=headers), timeout=2) as r:
            return json.load(r)["state"]
    def post(path, obj=None):
        # Always incomplete; no legitimate device, process, grant, output
        # selection or consent is ever supplied to the real API.
        body = json.dumps(obj or {}).encode("utf8")
        try:
            with opener.open(urllib.request.Request(base+path, data=body, headers=headers, method="POST"),timeout=2) as r:
                return r.status
        except urllib.error.HTTPError as e:
            code=e.code
            e.close()
            return code
    assert get_state()=="stopped"
    lab = [post("/api/session/receiver-validation/"+p) for p in ("prepare","start","cancel")]
    daily = [post("/api/session/receiver-process/"+p) for p in ("prepare","cancel")]
    fake_start = post("/api/session/start", {"outputRoute":"receiverProcessV1"})
    invalid_stop = [post("/api/session/stop", payload) for payload in
                    ({}, {"sessionId": "not-a-uuid"}, {"sessionId": "33333333-3333-4333-8333-333333333333"})]
    stopped = get_state()=="stopped"
    check("actual isolated idle player rejects missing malformed and stale Stop IDs",
          invalid_stop == [400,400,409] and stopped, str(invalid_stop))
    if variant=="ordinary":
        for phase, status in zip(("prepare","start","cancel"),lab):
            check(f"production player exposes no wireless validation {phase} route", status==404)
        check("unavailable wireless validation routes leave the session stopped", stopped)
        for phase, status in zip(("prepare","cancel"),daily):
            check(f"production player exposes no daily wireless {phase} route", status==404)
        check("production player rejects daily output route without authority", fake_start==400 and stopped)
    elif variant=="daily":
        check("daily candidate rejects experiment and missing/forged daily authority without activation",
              lab==[404,404,404] and daily==[400,400] and fake_start==400 and stopped, str((lab,daily,fake_start)))
    else:
        check("lab candidate rejects daily wireless authority and missing experiment grant",
              lab==[400,412,400] and daily==[404,404] and fake_start==400 and stopped, str((lab,daily,fake_start)))


def run(player, variant, out):
    out.mkdir(parents=True, exist_ok=True)
    before = hashlib.sha256(player.read_bytes()).hexdigest()
    checks=[]; issues=[]
    def check(name, condition, detail=""):
        checks.append({"name":name,"pass":bool(condition),"detail":detail})
        print(("PASS " if condition else "FAIL ")+name+(" — "+detail if detail else ""))
        if not condition:
            raise AssertionError(name+": "+detail)
    def inspect(opener, base, token):
        actual_routes(opener,base,token,variant,check)
        try:
            with opener.open(base+"/apex5-local.png",timeout=2) as r:
                photo=hashlib.sha256(r.read()).hexdigest()==PHOTO_HASH
                if not photo: raise AssertionError("OEM image hash mismatch")
        except urllib.error.HTTPError as e:
            if e.code!=404: raise
            e.close();photo=False
        with ui.sync_playwright() as pw:
            real=pw.chromium.launch(headless=True,executable_path=os.environ.get("BT_CHROME"),
                args=["--disable-gamepad-platform","--disable-background-networking"])
            browser=MockBrowser(real,base,variant)
            if variant=="ordinary":
                ordinary_views(browser,base,token,check,issues,out,photo)
            else:
                candidate_views(browser,base,token,check,issues)
            real.close()
            if browser.escaped: raise AssertionError(browser.escaped[:10])
        # Prove browser actions did not activate the REAL session after mocks.
        with opener.open(urllib.request.Request(base+"/api/session",headers={"X-BT-Haptics-Token":token}),timeout=2) as r:
            check("isolated browser never started the actual session", json.load(r)["state"]=="stopped")
    launch.check_label(player)
    launch.smoke(player,inspection=inspect)
    if issues: raise AssertionError(issues[:10])
    if hashlib.sha256(player.read_bytes()).hexdigest()!=before: raise AssertionError("player changed")
    (out/"report.json").write_text(json.dumps({"summary":"PASS","issues":[],"checks":checks,
        "variant":variant,"isolated_no_device":True,"exe_sha256":before},ensure_ascii=False,indent=2),encoding="utf8")
    print(f"PASS isolated actual {variant} EXE browser contract: {len(checks)} checks; SHA256 {before}")


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--player",type=Path,required=True)
    p.add_argument("--variant",choices=["ordinary","daily","lab"],required=True)
    p.add_argument("--out",type=Path,required=True)
    a=p.parse_args()
    run(a.player.resolve(strict=True),a.variant,a.out.resolve())
