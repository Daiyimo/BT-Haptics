#!/usr/bin/env python3
"""BT-Haptics real-browser E2E smoke (no hardware)."""
from __future__ import annotations
import argparse, hashlib, json, os, re, socket, subprocess, sys, tempfile, time, urllib.parse, urllib.request
from collections import Counter
from contextlib import contextmanager
from datetime import datetime
from pathlib import Path
import wave
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
PARTIAL = "partial: profile save/reload is blocked without a connected supported controller (state.demo disables save)."
VIIPER_DLL_SHA256 = '6bbb42ad59d633ec48744dbf373dcbfab323c9a338921bc0ca3d6c92332fb8b3'

def s6_hardware_capabilities(pid='5173', code='KP70C', name='北通鲲鹏70 6D升级款'):
    positions = [
        ('leftShoulder', 'shoulder'), ('rightShoulder', 'shoulder'),
        ('leftGrip', 'grip'), ('rightGrip', 'grip'),
        ('leftTrigger', 'trigger'), ('rightTrigger', 'trigger'),
    ]
    return {
        'version': 1,
        'model': {'brand': 'beitong', 'code': code, 'name': name, 'vendorId': '20BC',
                  'productId': pid, 'identity': 'catalogPid', 'policy': 'S6'},
        'evidence': {'physicalDevice': 'present', 'receiver': 'present',
                     'controllerConnection': 'confirmed', 'transport': 'receiver',
                     'inputObserved': True, 'physicalBinding': 'unverified',
                     'directControl': True, 'sessionAttached': False,
                     'hardwareVerified': False},
        'physical': {'positions': [
            {'id': key, 'kind': kind, 'presence': 'present'} for key, kind in positions
        ]},
        'audio': {'maxChannels': 6, 'relation': 'independent', 'positions': [
            {'id': key, 'kind': kind, 'availability': 'available', 'independent': True,
             'effect': 'force' if kind == 'trigger' else 'vibration'} for key, kind in positions
        ]},
        'triggers': {'vibration': 'none', 'mechanicalResistance': 'supported',
                     'sharedTriggers': False, 'gamePulseCandidate': False,
                     'gamePulseEnabled': False, 'gamePulseDefaultEnabled': False},
        'dsp': {'nominalShape': 'six', 'enabledOutput': 'six'},
        'output': {'applicationEligible': True, 'hardwareVerified': False, 'reason': None},
        'native': {'input': True, 'rawM': True, 'gyro': True, 'dualSense': True, 'driver': True},
    }

def apex5_mapped_descriptor():
    return {
        'version': 1, 'usagePage': '0001', 'usage': '0005',
        'inputReportBytes': 15, 'outputReportBytes': 0, 'featureReportBytes': 0,
        'reportId': 0, 'buttonPage': '0009', 'buttonUsageMin': 1, 'buttonUsageMax': 10,
        'values': [
            {'page': '0001', 'usage': usage, 'bits': bits,
             'logicalMin': logical_min, 'logicalMax': logical_max, 'hasNull': has_null}
            for usage, bits, logical_min, logical_max, has_null in (
                ('0030', 16, 0, 65535, False), ('0031', 16, 0, 65535, False),
                ('0032', 16, 0, 65535, False), ('0033', 16, 0, 65535, False),
                ('0034', 16, 0, 65535, False), ('0039', 4, 1, 8, True),
            )
        ],
    }

def apex5_hardware_capabilities(receiver=True, input=False, group='IG_00'):
    positions = [
        ('leftShoulder', 'shoulder', 'absent'),
        ('rightShoulder', 'shoulder', 'absent'),
        ('leftGrip', 'grip', 'present'), ('rightGrip', 'grip', 'present'),
        ('leftTrigger', 'trigger', 'present'), ('rightTrigger', 'trigger', 'present'),
    ]
    mapped = {
        'source': 'ig00-hid-mapped', 'mappedPhysicalBindingVerified': True,
        'interfaceGroup': group,
        'descriptor': apex5_mapped_descriptor(),
    }
    return {
        'version': 1,
        'model': {'brand': 'flydigi', 'code': 'APEX5', 'name': '飞智八爪鱼5（APEX 5）',
                  'vendorId': '37D7', 'productId': '2501', 'identity': 'flydigiVendorPid',
                  'policy': None},
        'evidence': {
            'physicalDevice': 'present', 'receiver': 'present' if receiver else 'absent',
            'controllerConnection': 'unknown', 'transport': 'receiver' if receiver else 'usb',
            'inputObserved': input, 'physicalBinding': 'unverified', 'directControl': False,
            'sessionAttached': False, 'hardwareVerified': False,
        },
        'physical': {'positions': [
            {'id': key, 'kind': kind, 'presence': presence}
            for key, kind, presence in positions
        ]},
        'audio': {'maxChannels': 0, 'relation': 'unknown', 'positions': [
            {'id': key, 'kind': kind, 'availability': 'unavailable',
             'independent': False, 'effect': 'none'} for key, kind, _ in positions
        ]},
        'triggers': {
            'vibration': 'unknown', 'mechanicalResistance': 'documentedIntent',
            'sharedTriggers': False, 'gamePulseCandidate': False,
            'gamePulseEnabled': False, 'gamePulseDefaultEnabled': False,
        },
        'dsp': {'nominalShape': 'dualGripContinuous', 'enabledOutput': 'none'},
        'output': {'applicationEligible': False, 'hardwareVerified': False,
                   'reason': 'readonly_candidate'},
        'native': {'input': False, 'rawM': False, 'gyro': False,
                   'dualSense': False, 'driver': False},
        'mappedInput': mapped,
    }

def mapped_input_fixture(device_id, *, state='valid', buttons=0, axes=None, hat=None, z=0,
                         last_valid_age_ms=0, retry_after_ms=25, group='IG_00'):
    """Build a fake /api/test/input payload; never touch real HID or XInput."""
    if state == 'valid':
        return {
            'deviceId': device_id, 'source': 'ig00-hid-mapped', 'available': True,
            'interfaceGroup': group,
            'state': 'valid', 'message': f'{group} 只读映射输入已连接（固件映射，不是物理原始按键）。',
            'lastValidAgeMs': last_valid_age_ms, 'retryAfterMs': retry_after_ms,
            'physicalBindingVerified': False, 'mappedPhysicalBindingVerified': True,
            'outputVerified': False, 'buttons': buttons,
            'axes': list(axes) if axes is not None else [0.0, 0.0, 0.0, 0.0],
            'hat': hat, 'z': z, 'triggers': None, 'extraButtons': None,
        }
    if state not in ('waiting', 'busy', 'timeout', 'disconnected', 'invalid', 'stale'):
        raise ValueError(f'unsupported mapped report state: {state}')
    return {
        'deviceId': device_id, 'source': 'ig00-hid-mapped', 'available': False,
        'interfaceGroup': group,
        'state': state, 'message': f'{group} 只读映射输入当前没有新鲜样本。',
        'lastValidAgeMs': None, 'retryAfterMs': retry_after_ms,
        'physicalBindingVerified': False, 'mappedPhysicalBindingVerified': True,
        'outputVerified': False, 'buttons': None, 'axes': None, 'hat': None, 'z': None,
        'triggers': None, 'extraButtons': None,
    }

def free_port():
    with socket.socket() as s:
        s.bind(('127.0.0.1', 0))
        return s.getsockname()[1]

def is_device_scan(url):
    """Match the fixture scan regardless of query order or the optional activity flag."""
    parsed = urllib.parse.urlsplit(url)
    query = urllib.parse.parse_qs(parsed.query, keep_blank_values=True)
    return (parsed.path == '/api/devices' and query.get('details') == ['true']
            and query.get('activity', ['1']) == ['1']
            and set(query) <= {'details', 'activity'})

def wait_health(base, proc, timeout=30):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        if proc.poll() is not None:
            raise RuntimeError(f'candidate exited with code {proc.returncode} before health check')
        try:
            with urllib.request.urlopen(base + '/api/health', timeout=1) as r:
                if r.status == 200: return
        except Exception as e: last = e
        time.sleep(0.25)
    raise RuntimeError(f'health timeout: {last}')

def wait_token(data_dir, proc, timeout=10):
    path = Path(data_dir) / 'api-token.txt'
    end = time.time() + timeout
    while time.time() < end:
        if proc.poll() is not None:
            raise RuntimeError(f'candidate exited with code {proc.returncode} before writing api-token.txt')
        try:
            token = path.read_text(encoding='utf-8').strip()
            if token: return token
        except OSError:
            pass
        time.sleep(0.05)
    raise RuntimeError(f'token file timeout: {path}')

@contextmanager
def launch(executable, extra, out, tag, data_dir=None):
    port = free_port()
    log = open(out / f'{tag}-{port}.log', 'w', encoding='utf-8')
    creation = getattr(subprocess, 'CREATE_NO_WINDOW', 0)
    env = os.environ.copy()
    if data_dir is not None:
        env['BT_HAPTICS_DATA_DIR'] = str(data_dir)
    proc = subprocess.Popen([str(executable), '--no-browser', '--port', str(port), *extra],
                            env=env, stdout=log, stderr=subprocess.STDOUT, creationflags=creation)
    base = f'http://127.0.0.1:{port}'
    try:
        wait_health(base, proc)
        if data_dir is None:
            raise RuntimeError('E2E launch requires a dedicated data directory for the API token')
        yield base, wait_token(data_dir, proc)
    finally:
        if proc.poll() is None:
            proc.terminate()
            try: proc.wait(5)
            except subprocess.TimeoutExpired:
                proc.kill(); proc.wait(5)
        log.close()

def image_dimensions(page, src):
    return page.evaluate("(src) => new Promise(resolve => { const i = new Image(); i.onload = () => resolve([i.naturalWidth, i.naturalHeight]); i.onerror = () => resolve([]); i.src = src; })", src)

def accept_dialog(dialog):
    dialog.accept()

def idle_metadata_fixture(route):
    """Known read-only background APIs for test fixtures with no provider/game."""
    req = route.request
    if req.method != "GET":
        return False
    path = urllib.parse.urlsplit(req.url).path
    data = {
        "/api/apex-provider/status": {"stage": "idle"},
        "/api/games/running": {"matches": [], "complete": True, "catalogCount": 0},
        "/api/games/flydigi-catalog": {"games": [], "evidence": "catalog-metadata-only"},
    }
    if path not in data:
        return False
    route.fulfill(json=data[path], content_type="application/json")
    return True


def local_safe_mode():
    return os.environ.get("BT_HAPTICS_E2E_LOCAL_SAFE") == "1"


# Full E2E can run on a developer machine without waking controllers.
# Page-specific fixtures take priority; an unexpected hardware request must
# fail, not silently escape to the real player. The CI invocation is unchanged.
def local_safe_route(route, issues):
    req = route.request
    url = urllib.parse.urlsplit(req.url)
    path = url.path
    safe_metadata = {
        "/api/health", "/api/status", "/api/options", "/api/session",
        "/api/session/diagnostics", "/api/drivers", "/api/audio/default-playback",
        "/api/audio/processes", "/api/audio/render-formats", "/api/audio/rear-endpoints",
        "/api/games/running", "/api/games/flydigi-catalog", "/api/apex-provider/status"
    }
    local = url.scheme == "http" and url.hostname == "127.0.0.1"
    software_bridge = (path in ("/api/session/bridge-loopback", "/api/session/stop")
                       and urllib.parse.urlsplit(req.frame.url).path == "/bridge-lab/")
    if local and ((req.method == "GET" and (not path.startswith("/api/") or path in safe_metadata
                                           or path.startswith("/api/games/process-icon/")))
                  or (req.method == "POST" and (path in ("/api/audio/preview", "/api/audio/replay")
                                                or software_bridge))):
        return route.continue_()
    issues.append(f"local safe mode blocked unexpected request: {req.method} {path}")
    return route.abort()


def simulate_clean_artwork():
    return os.environ.get("BT_HAPTICS_E2E_SIMULATE_CLEAN_ARTWORK") == "1"


def install_clean_art_view(page, issues):
    # Only local developer playback of the clean-CI UI state. Do not modify
    # installed OEM applications, the real HTTP probe, or the product bytes.
    def release_document(route):
        req = route.request
        if req.method != "GET":
            issues.append("clean-art simulation received a non-GET document")
            return route.abort()
        response = route.fetch(max_redirects=0)
        if response.status != 200:
            issues.append(f"clean-art simulation document HTTP {response.status}")
            return route.abort()
        def classes(match):
            return '<html lang="zh-CN" class="' + " ".join(
                item for item in match.group(1).split() if item != "local-apex5-art") + '">'
        html, count = re.subn(r'<html lang="zh-CN" class="([^"]*)">', classes, response.text(), count=1)
        if count != 1:
            issues.append("clean-art simulation did not find the real launcher document")
            return route.abort()
        return route.fulfill(response=response, body=html)
    # Exact local document and optional OEM paths only. Unexpected image
    # requests receive 404 and remain errors in the normal browser collector.
    page.context.route(re.compile(r"^http://127\.0\.0\.1:\d+/(?:release/?)?(?:\?.*)?$"), release_document)
    page.context.route(re.compile(r"^http://127\.0\.0\.1:\d+/(?:apex5-local\.png|pad/[0-9a-fA-F]{4}(?:\.svg)?)$"),
                       lambda route: route.fulfill(status=404, content_type="text/plain", body="optional artwork absent"))


def attach(page, issues, demo_scan=True):
    if local_safe_mode():
        page.context.route("**/*", lambda route: local_safe_route(route, issues))
    if simulate_clean_artwork():
        if not local_safe_mode():
            raise RuntimeError("Clean artwork simulation requires the explicit local-safe mode")
        install_clean_art_view(page, issues)
    if os.environ.get("BT_HAPTICS_E2E_DEMO") == "1":
        # Page-level device fixtures still take priority over this empty scan.
        # A context that owns its own strict scan fixture must opt out, or its
        # later-registered context route would shadow that fixture.
        if demo_scan:
            page.context.route(is_device_scan, lambda route: route.fulfill(json=dict(devices=[], issue=None)))
        page.add_init_script("navigator.getGamepads = () => []")
    page.on('console', lambda m: issues.append(f'console.{m.type}: {m.text[:300]}') if m.type == 'error' else None)
    page.on('pageerror', lambda e: issues.append(f'pageerror: {str(e)[:300]}'))
    page.on('response', lambda r: issues.append(f'http {r.status}: {r.url}') if r.status >= 400 else None)
    page.on('dialog', accept_dialog)

def new_page(browser, token, **kwargs):
    context = browser.new_context(**kwargs)
    context.add_init_script(f"sessionStorage.setItem('bth-api-token', {json.dumps(token)});")
    context.add_init_script("localStorage.setItem('bth-guide-seen', '1')")
    return context.new_page()

def wait_until(page, expression, timeout=10000):
    # Chromium may enforce CSP on the string eval used by wait_for_function.
    # Evaluate directly over Playwright's protocol without relaxing the page policy.
    deadline = time.monotonic() + timeout / 1000
    while not page.evaluate(expression):
        if time.monotonic() >= deadline:
            raise TimeoutError(expression + " | " + page.locator("body").inner_text()[:350])
        page.wait_for_timeout(50)

def tester_snapshot(page):
    """Read related tester fields in one evaluate so a render cannot tear the snapshot."""
    return page.evaluate("""() => {
        const text = id => document.getElementById(id)?.textContent ?? null;
        const panel = document.getElementById('testMultiKeys');
        return {
            mapping: text('testMapping'),
            physicalState: panel?.dataset.state ?? null,
            leftAxes: text('testLeftAxes'),
            rightAxes: text('testRightAxes'),
            lt: text('testLtValue'),
            rt: text('testRtValue'),
            pressed: Array.from(document.querySelectorAll('#testButtons .pressed strong'),
                node => node.textContent),
            nativePressed: Array.from(
                document.querySelectorAll('.test-native-art [data-test-button].pressed'),
                node => node.dataset.testButton)
        };
    }""")

def wait_for_tester(page, ready, description, timeout=10000):
    """Wait on atomic snapshots with the same default budget as wait_until."""
    deadline = time.monotonic() + timeout / 1000
    while True:
        snapshot = tester_snapshot(page)
        if ready(snapshot):
            return snapshot
        if time.monotonic() >= deadline:
            raise TimeoutError(
                description + '; last snapshot: ' + json.dumps(snapshot, ensure_ascii=False))
        page.wait_for_timeout(50)

def buttons_fixture(device_id, *, state='valid', mask=0, buttons=0, axes=None, triggers=None,
                    extra_buttons=0, last_valid_age_ms=0, retry_after_ms=100):
    """Build a /api/test/buttons payload with the server's state/age/backoff contract."""
    if state == 'valid':
        return {
            'deviceId': device_id, 'state': 'valid', 'available': True,
            'message': '映射前物理输入已连接。', 'mask': mask, 'buttons': buttons,
            'axes': list(axes) if axes is not None else [0, 0, 0, 0],
            'triggers': list(triggers) if triggers is not None else [0, 0],
            'extraButtons': extra_buttons, 'lastValidAgeMs': last_valid_age_ms,
            'retryAfterMs': retry_after_ms,
        }
    if state not in ('noReport', 'stale'):
        raise ValueError(f'unsupported physical report state: {state}')
    return {
        'deviceId': device_id, 'state': state, 'available': False,
        'message': '未收到映射前的物理按键报告。' if state == 'noReport'
        else '物理按键数据已过期，等待重新读取。',
        'mask': 0, 'buttons': None, 'axes': None, 'triggers': None, 'extraButtons': None,
        'lastValidAgeMs': last_valid_age_ms, 'retryAfterMs': retry_after_ms,
    }

def check_browser_rumble(browser, base, token, check, issues):
    page = browser.new_page()
    attach(page, issues)
    device = dict(id='rumble-fixture', settingsKey='rumble-fixture', pid='5174', modelCode='RUMBLE',
                  name='北通浏览器震动测试', art='kunpeng706d.png', transport='usb', channelCount=6,
                  details='RUMBLE · 20BC:5174', input=True, access='ready', shoulders=True, direct=True,
                  nativeRhythm=False, nativeButtons=False, forceTriggers=False,
                  verified=True, candidate=False,
                  status='浏览器震动 fixture（无真实设备）')
    profile = dict(sourceMode='custom', audioResponse='continuous', shoulder=False, shoulderGain=65,
                   shoulderThreshold=2, grip=True, audioGrip=True, gripGain=50, gripThreshold=5,
                   trigger=False, triggerPress=False, adaptiveTriggers=False, triggerGain=65,
                   triggerThreshold=20, base=9, kick=30, start=12, frequency=20, sensitivity=100,
                   channels=[None] * 6, effects={}, dialogue=False, bgm=False, gripBgm=False,
                   shoulderBgm=False)
    dualsense = dict(gains=[65] * 4, enabled=[True] * 4)
    status = dict(version='fixture', build='fixture', port=0,
                  profileDirectory='fixture', logDirectory='fixture',
                  session=dict(state='stopped', running=False, workerActive=False, sessionId=None,
                               engine=None, message=''),
                  activeDevice=None,
                  inputRates=[dict(deviceId='rumble-fixture', hertz=0,
                                   battery=dict(percent=50, charging=False))],
                  drivers=dict(), keepAwake=dict(responding=False, message='fixture'),
                  configurationWarning='')
    scan = dict(devices=[device], issue=None)
    def handle(route):
        req = route.request
        path = urllib.parse.urlsplit(req.url).path
        if req.method == 'GET' and is_device_scan(req.url):
            return route.fulfill(json=scan, content_type='application/json', headers={'ETag':'"fixture"'})
        if req.method == 'GET' and path == '/api/status':
            return route.fulfill(json=status, content_type='application/json')
        if req.method == 'GET' and path == '/api/options':
            return route.fulfill(json=dict(startAtLogin=False, keepAwake=True),
                                 content_type='application/json', headers={'ETag':'"fixture"'})
        if req.method == 'GET' and path == '/api/devices/rumble-fixture/profile':
            return route.fulfill(json=profile, content_type='application/json', headers={'ETag':'"fixture"'})
        if req.method == 'GET' and path == '/api/devices/rumble-fixture/presets':
            return route.fulfill(json=[], content_type='application/json', headers={'ETag':'"fixture"'})
        if req.method == 'GET' and path == '/api/devices/rumble-fixture/dualsense':
            return route.fulfill(json=dualsense, content_type='application/json', headers={'ETag':'"fixture"'})
        if req.method == 'GET' and path == '/api/audio/default-playback':
            return route.fulfill(json=dict(name='fixture playback'), content_type='application/json')
        if req.method == 'GET' and path == '/api/audio/processes':
            return route.fulfill(json=[], content_type='application/json')
        if req.method == 'GET' and path == '/api/devices/rumble-fixture/report-rate':
            return route.fulfill(json=dict(supported=False, rateHz=None, message='fixture'),
                                 content_type='application/json')
        if (req.method == 'GET' and path == '/api/test/input/5174'
                and urllib.parse.parse_qs(urllib.parse.urlsplit(req.url).query) == {'deviceId': ['rumble-fixture']}):
            # Browser rumble uses a synthetic Gamepad; no backend XInput
            # observation exists. This truthful exact-ID response is not an
            # input sample and may never authorize a pulse.
            return route.fulfill(json={'deviceId': 'rumble-fixture', 'available': False},
                                 content_type='application/json')
        if idle_metadata_fixture(route):
            return
        # Cut off every other API request. The fixture page must never reach
        # the local service for a real scan, write, or motor command.
        issues.append(f"unmocked browser-rumble fixture: {req.method} {path}")
        return route.fulfill(status=404, json=dict(error='E2E fixture: API blocked'))
    page.route('**/api/**', handle)
    page.add_init_script("""
        window.pulses = [];
        window.makeRumblePad = (id) => ({index: 0, id, connected: true, mapping: 'standard',
          buttons: Array.from({length:17}, () => ({pressed:false, value:0})), axes: [0,0,0,0],
          hapticActuators: [{pulse: async (...args) => { pulses.push(args); return true; }}]});
        window.rumblePad = window.makeRumblePad('20bc-5174-BEITONG');
        navigator.getGamepads = () => window.rumblePad ? [window.rumblePad] : [];
    """)
    page.goto(base + '/release/#gamepad-test&bth-token=' + token)
    both = page.locator('[data-test-rumble="both"]')
    wait_until(page, """!document.querySelector('[data-test-rumble="both"]').disabled""")
    check('pulse-only controller offers combined vibration only', both.inner_text() == '整体震动'
          and page.locator('[data-test-rumble="left"]').is_disabled()
          and page.locator('[data-test-rumble="right"]').is_disabled())
    both.click()
    wait_until(page, "document.querySelector('#testRumbleHint').textContent.includes('已完成')")
    check('pulse-only test sends a single bounded vibration', page.evaluate('pulses') == [[0.5, 400]])

    # An empty verified-device list must fail closed: a browser pad alias alone
    # is never enough to send a pulse, and a forced click must still send none.
    scan['devices'] = []
    page.evaluate("async () => { const { refreshDevices } = await import('/workspace.js'); await refreshDevices(); }")
    wait_until(page, "document.querySelector('#deviceCount').textContent.trim() === '0 台'")
    wait_until(page, "document.querySelector('[data-test-rumble=\"both\"]').disabled")
    check('empty device list disables browser rumble',
          page.locator('[data-test-rumble="left"]').is_disabled()
          and '无法确认浏览器震动目标' in page.locator('#testRumbleHint').inner_text())
    # Bypass only the UI-disabled flag so the runtime target guard must reject the event.
    # Enable and dispatch in one JS turn: the 25ms render loop cannot intervene.
    both.evaluate("""button => {
        button.disabled = false;
        try { button.dispatchEvent(new MouseEvent('click', {bubbles: true, cancelable: true})); }
        finally { button.disabled = true; }
    }""")
    page.wait_for_timeout(100)
    check('empty device list click sends no pulse', page.evaluate('pulses') == [[0.5, 400]])

    # An unknown browser pad is not bound to a stale target either.
    page.evaluate("window.rumblePad = window.makeRumblePad('Unknown USB Gamepad')")
    wait_until(page, "Array.from(document.querySelectorAll('#testDeviceSelect option')).some(o => o.textContent.includes('Unknown USB Gamepad'))")
    page.evaluate("""() => {
        const select = document.getElementById('testDeviceSelect');
        const option = Array.from(select.options).find(o => o.textContent.includes('Unknown USB Gamepad'));
        select.value = option.value;
        select.dispatchEvent(new Event('change'));
    }""")
    wait_until(page, "document.querySelector('[data-test-rumble=\"both\"]').disabled")
    check('unknown browser target disables rumble',
          '无法确认浏览器震动目标' in page.locator('#testRumbleHint').inner_text())
    # Bypass only the UI-disabled flag so the runtime target guard must reject the event.
    # Enable and dispatch in one JS turn: the 25ms render loop cannot intervene.
    both.evaluate("""button => {
        button.disabled = false;
        try { button.dispatchEvent(new MouseEvent('click', {bubbles: true, cancelable: true})); }
        finally { button.disabled = true; }
    }""")
    page.wait_for_timeout(100)
    check('unknown browser target click sends no pulse', page.evaluate('pulses') == [[0.5, 400]])
    wait_until(page, "document.querySelector('#testController .test-native-art image')?.getAttribute('href') === null")
    unknown_snapshot = page.evaluate("""() => ({
        href: document.querySelector('#testController .test-native-art image')?.getAttribute('href') ?? '',
        neutral: document.querySelector('#testController .test-native-art')?.classList.contains('test-neutral-art') ?? false,
        marks: document.querySelectorAll('#testController .test-native-art .pressed, #testController .test-native-art .tested').length,
        mapping: document.getElementById('testMapping')?.textContent ?? '',
        name: document.getElementById('testDeviceName')?.textContent ?? '',
        hint: document.getElementById('testLayoutHint')?.textContent ?? '',
    })""")
    check('unknown browser input uses neutral observation without fake highlights',
          unknown_snapshot['href'] == '' and unknown_snapshot['neutral']
          and unknown_snapshot['marks'] == 0
          and 'XInput 数字观察' in unknown_snapshot['mapping']
          and 'Unknown USB Gamepad' in unknown_snapshot['name']
          and '设备识别异常' in unknown_snapshot['hint'], json.dumps(unknown_snapshot, ensure_ascii=False))

    copied = browser.new_page()
    attach(copied, issues)
    copied.route('**/api/**', handle)
    copied.goto(page.url)
    check('copied address explains tray authorization and hides controls',
          copied.locator('.access-help').is_visible() and '默认浏览器' in copied.locator('.access-help').inner_text()
          and not copied.locator('#sessionButton').count())
    copied.close()
    page.close()

def check_apex5_direct_grip_ui(browser, base, token, check, issues, out):
    """Positive start/stop UI fixture; every API including start is fake."""
    page = new_page(browser, token)
    attach(page, issues)
    page.add_init_script("navigator.getGamepads = () => []")
    hardware = apex5_hardware_capabilities(receiver=False, group='IG_02')
    device = dict(id='apex-direct-fixture', settingsKey='apex-direct-fixture', pid='2501',
                  modelCode='APEX5', name='APEX 5 直连 fixture', brand='flydigi', provider='flydigi',
                  vendorId='37D7', containerId='01'*16, art='flydigi/apex5-generic', transport='usb',
                  access='readonly', input=False, inputObserved=False, verified=False, candidate=True,
                  outputVerified=False, sessionAttached=False, direct=False, nativeButtons=False,
                  nativeRhythm=False, shoulders=False, channelCount=2, gripContinuous=True,
                  mappedPhysicalBindingVerified=True, mappedInput=hardware['mappedInput'],
                  hardwareCapabilities=hardware, status='有线握把候选', details='有线握把候选',
                  directGripCandidate=True,
                  directGrip=dict(version=1, route='wiredHidGripV1', candidate=True, transport='wired',
                                  collection='FFA0:0001', reportInputId=4, reportOutputId=3,
                                  reportBytes=32, maxLevel=64, requiresRuntimeInfo=True, continuousVerified=False),
                  flydigiDiagnostics=dict(usbEnumerationComplete=True, usbParentCount=1,
                                          wiredUsbPresent=True, wirelessReceiverPresent=False, transport='usb'))
    profile = dict(sourceMode='custom', audioResponse='continuous', shoulder=False, shoulderGain=65,
                   shoulderThreshold=2, grip=True, audioGrip=True, gripGain=50, gripThreshold=5,
                   trigger=False, triggerPress=False, shoulderPress=False, adaptiveTriggers=False,
                   adapterInput=False, triggerGain=65, triggerThreshold=20, base=9, kick=30,
                   start=12, frequency=20, sensitivity=100, channels=[None]*6, effects={},
                   dialogue=False, bgm=False, gripBgm=False, shoulderBgm=False)
    stopped = dict(state='stopped', running=False, workerActive=False, sessionId=None, engine=None, message='')
    status = dict(version='fixture', build='fixture', port=0, profileDirectory='fixture', logDirectory='fixture',
                  session=stopped.copy(), activeDevice=None, inputRates=[], drivers=dict(),
                  keepAwake=dict(responding=False,message='fixture'), configurationWarning='')
    writes = []
    style_writes = []
    provider_writes=[]
    catalog_writes=[]
    catalog=[]
    preset_writes=[]
    diag_writes=[]
    provider={"stage":"idle"}
    profile_tag = ['"fixture"']
    scan = dict(devices=[device], issue=None)
    def handle(route):
        req=route.request
        path=urllib.parse.urlsplit(req.url).path
        if req.method=='GET' and is_device_scan(req.url):
            return route.fulfill(json=scan, headers={'ETag':'"fixture"'})
        if req.method=='GET' and path=='/api/status': return route.fulfill(json=status)
        if req.method=='GET' and path=='/api/options':
            return route.fulfill(json=dict(startAtLogin=False,keepAwake=True), headers={'ETag':'"fixture"'})
        if req.method=='GET' and path=='/api/devices/apex-direct-fixture/profile':
            return route.fulfill(json=profile, headers={'ETag':profile_tag[0]})
        if req.method=='PUT' and path=='/api/devices/apex-direct-fixture/profile':
            style_writes.append((req.post_data_json, req.headers.get('if-match')))
            if req.headers.get('if-match') != profile_tag[0]:
                return route.fulfill(status=412,json=dict(error='fixture wrong ETag'))
            profile.update(req.post_data_json)
            profile_tag[0]='"fixture-rich"'
            return route.fulfill(json=profile,headers={'ETag':profile_tag[0]})
        if req.method=='GET' and path=='/api/devices/apex-direct-fixture/presets':
            return route.fulfill(json=preset_writes[-1] if preset_writes else [], headers={'ETag':'"fixture"'})
        if req.method=='PUT' and path=='/api/devices/apex-direct-fixture/presets':
            preset_writes.append(req.post_data_json)
            return route.fulfill(json=req.post_data_json,headers={'ETag':'"fixture"'})
        if req.method=='GET' and path=='/api/games/flydigi-catalog':
            return route.fulfill(json=dict(games=catalog,evidence='catalog-metadata-only'))
        if req.method=='POST' and path.startswith('/api/games/flydigi-catalog/'):
            catalog_writes.append(path);catalog.clear()
            if path.endswith('/installed'):
                catalog.extend([dict(gameId='1',name='Synthetic Action',englishName='Action',evidence='catalog-metadata-only',vendorPs5Hint=True),dict(gameId='2',name='Synthetic Racing',englishName='Racing',evidence='catalog-metadata-only',vendorVibrationHint=True)])
            return route.fulfill(json=dict(games=catalog,evidence='catalog-metadata-only'))
        if req.method=='POST' and path=='/api/test/flydigi-ds-software':
            diag_writes.append(req.post_data_json)
            return route.fulfill(json=dict(softwareValidated=True,exactInputStages=9,feedbackRoles=True,zeroBarriers=True,realHardwareValidated=False,deviceTouched=False,virtualDeviceAttached=False))

        if req.method=='GET' and path=='/api/devices/apex-direct-fixture/dualsense':
            return route.fulfill(json=dict(gains=[65]*4,enabled=[True]*4,triggerVibration=False), headers={'ETag':'"fixture"'})
        if req.method=='GET' and path=='/api/audio/default-playback':
            return route.fulfill(json=dict(name='fixture playback'))
        if req.method=='GET' and path=='/api/audio/processes':
            return route.fulfill(json=[dict(id='12:34',pid=12,name='Synthetic game process')])
        if req.method=='GET' and path=='/api/audio/rear-endpoints':
            return route.fulfill(json=[dict(id='{fixture-quad}',mask=0x33,rateHz=48000,channels=4,name='Synthetic quad rear')])
        if req.method=='GET' and path=='/api/apex-provider/status':
            return route.fulfill(json=provider)
        if req.method=='POST' and path.startswith('/api/apex-provider/'):
            provider_writes.append((path,req.post_data_json))
            if path.endswith('/prepare'):
                provider.update(stage='approve-peer',sessionId='synthetic-managed-1',deviceId=device['id'],peerIdentity='23:45',peerImage=r'C:\Synthetic\trusted-provider.exe')
            elif path.endswith('/approve'):
                provider.update(stage='select-groups',capabilities=dict(groups=True,independentPcm=True,wholeMix=False),groups=[
                    dict(id='effects',name='synthetic effects',category='effects',hasPcm=True),
                    dict(id='left_detail',name='synthetic left detail',category='effects',hasPcm=True),
                    dict(id='folder',name='no pcm',category='fixture',hasPcm=False)])
            elif path.endswith('/select'):
                provider.update(stage='ready',mapping=r'Local\BTHaptics-Apex-fixture-mix',identity='24:46',receivedGroups=2,currentGroups=0,pcmPhase='waiting')
            elif path.endswith('/stop'):
                provider.clear();provider.update(stage='idle')
            return route.fulfill(json=provider)

        if req.method=='GET' and path=='/api/test/input/2501':
            return route.fulfill(json=mapped_input_fixture(device['id'], group='IG_02'))
        if req.method=='POST' and path=='/api/session/start':
            writes.append((path,req.post_data_json,req.headers.get('if-match')))
            status['session']=dict(state='running',running=True,workerActive=True,
                sessionId='550e8400-e29b-41d4-a716-446655440000',engine='Rust · 飞智 APEX 5 双握把',
                message='模拟运行',padBound=True,directGripRuntime='ready',directGripOwnerVerified=True,
                directGripContinuousVerified=False,directGripMaxLevel=64,
                sound=dict(voice=0,protected=0,muted=0,gainDb=0,unavailable=True,source=0))
            if 'telemetryFormat' in req.post_data_json:
                status['session'].update(engine='Rust · 飞智 APEX 5 遥测双握把',flydigiRequestedSource='telemetry',
                    flydigiEffectiveSource='telemetry',playbackGeneration=1,playbackGainPending=False,
                    playbackGain=9,playbackRevision='synthetic',flydigiTelemetry={'phase':'active','accepted':4,'rejected':0})
            status['activeDevice']=device
            return route.fulfill(json={})
        if req.method=='POST' and path=='/api/session/stop':
            writes.append((path,req.post_data_json,req.headers.get('if-match')))
            status['session']=stopped.copy(); status['activeDevice']=None
            return route.fulfill(json={})
        if idle_metadata_fixture(route):
            return
        if req.method!='GET': writes.append(('blocked:'+path,req.method,None))
        issues.append(f"unmocked APEX5 direct fixture: {req.method} {path}")
        return route.fulfill(status=404,json=dict(error='Offline fixture blocked'))
    try:
        page.route('**/api/**',handle)
        page.goto(base+'/release/#workspace')
        wait_until(page,"async () => {const {state}=await import('/state.js'); return state.selectedId === 'apex-direct-fixture' && !!state.profile && !state.loading;}")
        wait_until(page,"document.querySelector('#sessionButton').disabled && !document.querySelector('#setupProcessRow').hidden")
        check('APEX5 legacy implicit system is blocked until a source is chosen, no automatic request',
              page.locator('#sessionButton').is_disabled() and page.locator('#setupAudioProcess').input_value()=='' and not writes)
        page.locator('#setupSystemAudio').check()
        wait_until(page,"!document.querySelector('#sessionButton').disabled")
        check('Explicit all-computer music/audio selection enables start without starting automatically',
              '全电脑音频' in page.locator('#sessionButton').inner_text() and not writes)
        check('Flydigi basic quick selector has exactly three generic grip styles and no misleading Beitong game choices',
              page.locator('#quickMix option').evaluate_all("options=>options.map(o=>o.value)") ==
              ['', 'flydigi-clear', 'flydigi-rich', 'flydigi-voice'])
        check('APEX5 direct route offers grip controls, not DS or old native motor',
              page.locator('#basicGain').is_visible() and page.locator('#basicGain').is_enabled()
              and page.locator('[data-mode="dualsense"]').is_disabled()
              and page.locator('#setupMotorTest').is_hidden())
        page.screenshot(path=str(out/'apex5-direct-grip-ready.png'))
        page.evaluate("location.hash='#tuning'")
        page.locator('#flydigiGripStyle').wait_for(state='visible')
        check('APEX5 legacy profile selects clear style without changing output ownership',
              page.locator('#flydigiGripStyle').input_value()=='clear'
              and page.locator('#flydigiGripStyle').is_enabled() and not writes)
        check('APEX5 optional conditioning is visible, off by default and old adapter input is unavailable',
              page.locator('#soundControls').is_visible()
              and page.locator('#flydigiSoundHint').is_visible()
              and page.locator('#voiceFilter').input_value()=='off'
              and page.locator('#adapterInput').is_disabled())
        page.locator('#flydigiGripStyle').select_option('rich')
        page.locator('#voiceFilter').select_option('balanced')
        page.locator('#soundControls details summary').click()
        page.locator('#harmonicSuppression').check()
        page.locator('#autoGain').check()
        page.locator('#saveProfile').click()
        wait_until(page,"async () => {const {state}=await import('/state.js'); return state.profile.flydigiGripStyle==='rich' && !state.saving;}")
        check('APEX5 rich style saves via existing versioned profile route; no start',
              len(style_writes)==1 and style_writes[0][0].get('flydigiGripStyle')=='rich'
              and style_writes[0][0].get('voiceFilter')=='balanced'
              and style_writes[0][0].get('harmonicSuppression') is True
              and style_writes[0][0].get('autoGain') is True
              and style_writes[0][0].get('adapterInput') is False
              and style_writes[0][0].get('audioSourceExplicit') is True
              and style_writes[0][0].get('flydigiInputSource')=='system'
              and style_writes[0][1]=='"fixture"' and not writes,repr(style_writes))
        page.reload()
        wait_until(page,"async () => {const {state}=await import('/state.js'); return state.profile?.flydigiGripStyle==='rich' && !state.loading;}")
        check('APEX5 rich style and optional conditioning persist through profile reload',
              page.locator('#flydigiGripStyle').input_value()=='rich'
              and page.locator('#voiceFilter').input_value()=='balanced'
              and page.locator('#harmonicSuppression').is_checked()
              and page.locator('#autoGain').is_checked())
        page.screenshot(path=str(out/'apex5-layer-style-rich.png'))
        page.evaluate("location.hash='#workspace'")
        page.locator('#sessionButton').click()
        wait_until(page,"async () => {const {state}=await import('/state.js'); return state.session.directGripOwnerVerified === true;}")
        check('APEX5 real start handler sends only explicit selected device and versioned profile',
              writes==[('/api/session/start',dict(pid='2501',mode='audio',deviceId='apex-direct-fixture',audioSourceScope='system'),'"fixture-rich"')],
              repr(writes))
        page.evaluate("location.hash='#tuning'")
        page.locator('#flydigiGripStyle').wait_for(state='visible')
        wait_until(page,"document.querySelector('#flydigiGripStyle').disabled")
        check('APEX5 style selection is disabled while the verified mock session owns output',
              page.locator('#flydigiGripStyle').is_disabled() and len(style_writes)==1)
        wait_until(page,"document.querySelector('#soundStatus')?.textContent.includes('不可用')")
        check('APEX5 mock unavailable model reports real fallback state without claiming tracks',
              '回退' in page.locator('#soundStatus').inner_text() and len(style_writes)==1)
        page.evaluate("location.hash='#workspace'")
        page.locator('#sessionButton').click()
        wait_until(page,"async () => {const {state}=await import('/state.js'); return state.session.state === 'stopped';}")
        check('APEX5 explicit stop targets current session, no hidden writes',
              len(writes)==2 and writes[1][0]=='/api/session/stop' and
              writes[1][1].get('sessionId')=='550e8400-e29b-41d4-a716-446655440000',repr(writes))
        # Explicit process and rear selections never start, retain or substitute a target automatically.
        for source, selector, value, target in (
            ('process','#setupAudioProcess','12:34',dict(audioProcessId='12:34')),
            ('rear','#setupRearEndpoint','{fixture-quad}',dict(rearEndpointId='{fixture-quad}',rearChannelMask=0x33)),
        ):
            page.evaluate("location.hash='#tuning'")
            page.locator('#flydigiInputSource').wait_for(state='visible')
            page.locator('#flydigiInputSource').select_option(source)
            page.evaluate("location.hash='#workspace'")
            page.locator(selector).wait_for(state='visible')
            wait_until(page,f"Array.from(document.querySelector({json.dumps(selector)}).options).some(o=>o.value==={json.dumps(value)})")
            check('Explicit '+source+' starts with no selected target and no fallback',
                  page.locator(selector).input_value()=='' and page.locator('#sessionButton').is_disabled())
            page.locator(selector).select_option(value)
            wait_until(page,"!document.querySelector('#sessionButton').disabled")
            page.locator('#sessionButton').click()
            wait_until(page,"async () => {const {state}=await import('/state.js'); return state.session.directGripOwnerVerified===true;}")
            expected=dict(pid='2501',mode='audio',deviceId='apex-direct-fixture',audioSourceScope=source,**target)
            check('Explicit '+source+' request includes exactly selected typed target and saved source',
                  writes[-1]==('/api/session/start',expected,'"fixture-rich"') and style_writes[-1][0].get('flydigiInputSource')==source,repr(writes[-1]))
            page.evaluate("location.hash='#tuning'")
            wait_until(page,"document.querySelector('#flydigiInputSource').disabled")
            check('Active '+source+' source is locked',page.locator('#flydigiInputSource').is_disabled())
            page.evaluate("location.hash='#workspace'")
            page.locator('#sessionButton').click()
            wait_until(page,"async () => {const {state}=await import('/state.js'); return state.session.state==='stopped';}")
        page.evaluate("location.hash='#tuning'")
        page.locator('#flydigiInputSource').wait_for(state='visible')
        page.locator('#flydigiInputSource').select_option('apex-ring')
        page.evaluate("location.hash='#workspace'")
        page.locator('#setupApexMapping').wait_for(state='visible')
        check('External provider begins disabled without explicit identity',page.locator('#sessionButton').is_disabled())
        page.locator('#setupApexMapping').fill(r'Local\fixture-mix')
        page.locator('#setupApexIdentity').fill('12:0')
        check('Invalid external PID birth stays blocked',page.locator('#sessionButton').is_disabled())
        page.locator('#setupApexIdentity').fill('12:34')
        wait_until(page,"!document.querySelector('#sessionButton').disabled")
        page.locator('#sessionButton').click()
        wait_until(page,"async () => {const {state}=await import('/state.js');return state.session.directGripOwnerVerified===true;}")
        check('External realtime mix sends exact explicit typed provider not default audio',
              writes[-1]==('/api/session/start',dict(pid='2501',mode='audio',deviceId='apex-direct-fixture',audioSourceScope='apex-ring',apexMappingName=r'Local\fixture-mix',apexProducerIdentity='12:34'),'"fixture-rich"')
              and style_writes[-1][0].get('flydigiInputSource')=='apex-ring',repr(writes[-1]))
        page.evaluate("location.hash='#tuning'")
        wait_until(page,"document.querySelector('#flydigiInputSource').disabled")
        check('Active external realtime source cannot be changed',page.locator('#flydigiInputSource').is_disabled())
        page.evaluate("location.hash='#workspace'")
        page.locator('#sessionButton').click()
        wait_until(page,"async () => {const {state}=await import('/state.js'); return state.session.state==='stopped';}")
        check('All four explicit starts have matching isolated stops; no other writes',
              [w[0] for w in writes]==['/api/session/start','/api/session/stop']*4,repr(writes))
        # Web manages only our host and explicit user approval/group IDs.
        page.locator('#apexProviderPanel summary').click()
        page.locator('#apexProviderGameRefresh').click()
        wait_until(page,"Array.from(document.querySelector('#apexProviderGame').options).some(o=>o.value==='12:34')")
        page.locator('#apexProviderGame').select_option('12:34')
        page.locator('#apexProviderPrepare').click()
        page.locator('#apexProviderApprove').wait_for(state='visible')
        check('Managed provider prepare selects exact game and never starts motor',
              provider_writes==[('/api/apex-provider/prepare',dict(deviceId=device['id'],gameProcessId='12:34'))] and len(writes)==8,repr(provider_writes))
        page.locator('#apexProviderApprove').click()
        page.locator('#apexProviderGroups').wait_for(state='visible')
        check('Managed provider only offers declared PCM groups',
              page.locator('#apexProviderGroupList input[data-group-id]').count()==2 and page.locator('#apexProviderGroupList input[data-gain-group]').count()==2)
        page.locator('#apexProviderGroupList input[data-group-id="effects"]').check()
        page.locator('#apexProviderGroupList input[data-group-id="left_detail"]').check()
        page.locator('#apexProviderGroupList input[data-gain-group="left_detail"]').fill("50")
        page.locator('#apexProviderSelect').click()
        page.locator('#apexProviderUse').wait_for(state='visible')
        check('Web explicitly approves provider and selects independent registered groups',
              provider_writes[1:]==[('/api/apex-provider/approve',dict(sessionId='synthetic-managed-1',identity='23:45')),
                  ('/api/apex-provider/select',dict(sessionId='synthetic-managed-1',mode='independent',groupIds=['effects','left_detail'],groupGains={'left_detail':50}))] and len(writes)==8,repr(provider_writes))
        page.locator('#apexProviderUse').click()
        wait_until(page,"!document.querySelector('#sessionButton').disabled")
        check('Use selected groups fills exact managed ring without starting session',
              page.locator('#setupApexMapping').input_value()==r'Local\BTHaptics-Apex-fixture-mix' and page.locator('#setupApexIdentity').input_value()=='24:46' and len(writes)==8)
        page.locator('#apexProviderStop').click()
        wait_until(page,"document.querySelector('#apexProviderStop').hidden")
        check('Managed provider stop has exact host session, no motor write',
              provider_writes[-1]==('/api/apex-provider/stop',dict(sessionId='synthetic-managed-1')) and len(writes)==8 and page.locator('#sessionButton').is_disabled(),repr(provider_writes))
        page.evaluate("location.hash='#tuning'")
        page.locator('#flydigiInputSource').select_option('telemetry')
        page.evaluate("location.hash='#workspace'")
        page.locator('#setupTelemetryFormat').wait_for(state='visible')
        check('Telemetry requires explicit format before any start',page.locator('#sessionButton').is_disabled())
        page.locator('#setupTelemetryFormat').select_option('fh6')
        page.locator('#setupTelemetryPort').fill('5300')
        check('FH6 reserved ports stay blocked',page.locator('#sessionButton').is_disabled())
        page.locator('#setupTelemetryPort').fill('5310')
        wait_until(page,"!document.querySelector('#sessionButton').disabled")
        page.locator('#sessionButton').click()
        wait_until(page,"async () => {const {state}=await import('/state.js');return state.session.directGripOwnerVerified===true;}")
        check('Telemetry is exact typed source, no PCM target fallback',
              writes[-1]==('/api/session/start',dict(pid='2501',mode='audio',deviceId='apex-direct-fixture',audioSourceScope='telemetry',telemetryFormat='fh6',telemetryPort=5310,telemetrySenderPort=0),'"fixture-rich"')
              and style_writes[-1][0].get('flydigiInputSource')=='telemetry',repr(writes[-1]))
        page.locator('#proView').click()
        wait_until(page,"document.querySelector('#liveAudioFooter').hidden && document.querySelector('#playbackGain').disabled")
        check('Typed telemetry never shows audio gain, warning, or audio input waveform',
              page.locator('#liveAudioFooter').is_hidden() and page.locator('#playbackGain').is_disabled()
              and page.locator('#audioGainWarning').is_hidden()
              and '遥测' in page.locator('#waveform').get_attribute('aria-label')
              and page.locator('#raceDashboard').is_hidden() and page.locator('#waveform').is_hidden()
              and '有效包 4' in page.locator('#flydigiTelemetryLiveNote').inner_text()
              and '5300' not in page.locator('#flydigiTelemetryLiveNote').inner_text())
        page.locator('#sessionButton').click()
        wait_until(page,"async () => {const {state}=await import('/state.js');return state.session.state==='stopped';}")
        check('Telemetry stop controls exact fixture session',writes[-1][0]=='/api/session/stop' and len(writes)==10)
        page.evaluate("location.hash='#presets'")
        page.locator('#flydigiCatalogLocal').wait_for(state='visible')
        check('Catalog never imports installed data automatically and Flydigi hides Beitong import hints',not catalog_writes and page.locator('#betopPublicHint').is_hidden())
        page.locator('#flydigiCatalogLocal').click()
        wait_until(page,"document.querySelectorAll('#flydigiCatalogCards article').length===2")
        check('Metadata cards never present vendor hints as verified game support',
              '未验BT适配' in page.locator('#flydigiCatalogCards').inner_text() and len(writes)==10)
        page.locator('#flydigiCatalogSearch').fill('Racing')
        wait_until(page,"document.querySelectorAll('#flydigiCatalogCards article').length===1")
        page.locator('#flydigiCatalogTemplate').select_option('flydigi-rich')
        page.locator('#flydigiCatalogCards button').click()
        wait_until(page,"async()=>{const {state}=await import('/state.js');return state.presets.length===1;}")
        p=preset_writes[-1][0]['settings']
        check('Catalog creates original grip-only preset, not vendor effect data',
              p.get('flydigiGripStyle')=='rich' and p.get('audioResponse')=='continuous' and p.get('flydigiInputSource')=='process' and p.get('audioSourceExplicit') is False and p.get('grip') is True and not p.get('adaptiveResistance') and not p.get('trigger') and not p.get('shoulder') and len(writes)==10,repr(preset_writes))
        page.locator('#flydigiCatalogClear').click()
        wait_until(page,"document.querySelectorAll('#flydigiCatalogCards article').length===0")
        check('Catalog clear does not delete saved original presets',len(preset_writes)==1 and catalog_writes[-1].endswith('/clear'))
        page.evaluate("location.hash='#gamepad-test'")
        page.locator('#flydigiDsSoftwareCheck').wait_for(state='visible')
        check('DS software diagnostics never run automatically',not diag_writes)
        page.locator('#flydigiDsSoftwareCheck').click()
        wait_until(page,"document.querySelector('#flydigiDsSoftwareResult').textContent.includes('9')")
        check('Explicit DS software diagnostic reports only mock, no real hardware claim',
              len(diag_writes)==1 and '未验收' in page.locator('#flydigiDsSoftwareResult').inner_text() and len(writes)==10)




    finally:
        page.close()


def check_apex5_mapped_ui(browser, base, token, check, issues, out, local_apex5_art=False,
                          group='IG_00', receiver=True):
    """Offline APEX 5 mapped-input fixture; every API call is intercepted."""
    page = new_page(browser, token)
    attach(page, issues)
    page.add_init_script("navigator.getGamepads = () => []")
    mapped = mapped_input_fixture(
        'apex-fixture', buttons=0x0001, axes=[0.5, -0.5, 0.0, 0.0], hat=2, z=32768, group=group)
    hardware = apex5_hardware_capabilities(receiver=receiver, group=group)
    device = {
        'id': 'apex-fixture', 'settingsKey': 'apex-fixture', 'pid': '2501',
        'modelCode': 'APEX5', 'name': '飞智八爪鱼5（APEX 5）',
        'brand': 'flydigi', 'provider': 'flydigi', 'vendorId': '37D7',
        'containerId': '01' * 16, 'art': 'flydigi/apex5-generic',
        'transport': 'receiver' if receiver else 'usb', 'access': 'readonly', 'input': False,
        'inputObserved': False, 'verified': False, 'candidate': True,
        'outputVerified': False, 'mappedPhysicalBindingVerified': True,
        'mappedInput': hardware['mappedInput'],
        'sessionAttached': False, 'direct': False, 'nativeButtons': False,
        'shoulders': False, 'channelCount': 2,
        'details': (f'APEX5 · {group} 固件映射只读 · '
                    + ('2.4G 接收端已识别（控制器唤醒未确认）' if receiver
                       else 'USB 有线已识别（XInput 槽位仍未绑定）')),
        'status': f'已绑定 {group} 固件映射只读输入（XInput 槽位仍未绑定，禁止输出）',
        'hardwareCapabilities': hardware,
    }
    profile = dict(
        sourceMode='custom', audioResponse='continuous', shoulder=False, shoulderGain=65,
        shoulderThreshold=2, grip=True, audioGrip=True, gripGain=50, gripThreshold=5,
        trigger=False, triggerPress=False, adaptiveTriggers=False, triggerGain=65,
        triggerThreshold=20, base=9, kick=30, start=12, frequency=20, sensitivity=100,
        channels=[None] * 6, effects={}, dialogue=False, bgm=False, gripBgm=False,
        shoulderBgm=False)
    dualsense = dict(gains=[65] * 4, enabled=[True] * 4, triggerVibration=False)
    status = dict(
        version='fixture', build='fixture', port=0,
        profileDirectory='fixture', logDirectory='fixture',
        session=dict(state='stopped', running=False, workerActive=False, sessionId=None,
                     engine=None, message=''),
        activeDevice=None,
        inputRates=[dict(deviceId='apex-fixture', hertz=0,
                         battery=dict(percent=50, charging=False))],
        drivers=dict(), keepAwake=dict(responding=False, message='fixture'),
        configurationWarning='')
    scan = dict(devices=[device], issue=None)
    def handle(route):
        req = route.request
        path = urllib.parse.urlsplit(req.url).path
        if req.method == 'GET' and is_device_scan(req.url):
            return route.fulfill(json=scan, content_type='application/json',
                                 headers={'ETag': '"fixture"'})
        if req.method == 'GET' and path == '/api/status':
            return route.fulfill(json=status, content_type='application/json')
        if req.method == 'GET' and path == '/api/options':
            return route.fulfill(json=dict(startAtLogin=False, keepAwake=True),
                                 content_type='application/json',
                                 headers={'ETag': '"fixture"'})
        if req.method == 'GET' and path == '/api/devices/apex-fixture/profile':
            return route.fulfill(json=profile, content_type='application/json',
                                 headers={'ETag': '"fixture"'})
        if req.method == 'GET' and path == '/api/devices/apex-fixture/presets':
            return route.fulfill(json=[], content_type='application/json',
                                 headers={'ETag': '"fixture"'})
        if req.method == 'GET' and path == '/api/devices/apex-fixture/dualsense':
            return route.fulfill(json=dualsense, content_type='application/json',
                                 headers={'ETag': '"fixture"'})
        if req.method == 'GET' and path == '/api/audio/default-playback':
            return route.fulfill(json=dict(name='fixture playback'),
                                 content_type='application/json')
        if req.method == 'GET' and path == '/api/audio/processes':
            return route.fulfill(json=[], content_type='application/json')
        if req.method == 'GET' and path == '/api/test/input/2501':
            query = urllib.parse.parse_qs(urllib.parse.urlsplit(req.url).query)
            if query.get('deviceId') == ['apex-fixture']:
                return route.fulfill(json=data['mapped'], content_type='application/json')
        if idle_metadata_fixture(route):
            return
        issues.append(f"unmocked APEX5 mapped fixture: {req.method} {path}")
        return route.fulfill(status=404, json=dict(error='E2E fixture: API blocked'))
    data = {'mapped': mapped}
    page.route('**/api/**', handle)
    page.goto(base + '/release/#gamepad-test')
    wait_until(page, "async () => { const {state} = await import('/state.js'); "
                     "return state.devices.length === 1 && state.selectedId === 'apex-fixture'; }")
    check('Provider group list remains height bounded and scrollable under release CSP', page.evaluate("""() => {
        const s=getComputedStyle(document.querySelector('#apexProviderGroupList'));
        return s.overflowY === 'auto' && s.maxHeight !== 'none' && parseFloat(s.maxHeight) > 0;
    }"""))
    artwork = '/apex5-local.png' if local_apex5_art else None
    wait_until(page, f"document.querySelector('#testController .test-native-art image')"
                     f"?.getAttribute('href') === {json.dumps(artwork)}")
    wait_until(page, f"document.querySelector('#testModeLabel')?.textContent === "
                     f"{json.dumps('FLYDIGI · ' + group + ' MAPPED READ-ONLY')}")
    wait_until(page, f"document.querySelector('#testConnectionState')?.textContent === "
                     f"{json.dumps(group + ' 按键输入已更新（只读）')}")
    snapshot = page.evaluate("""() => {
        const text = id => document.getElementById(id)?.textContent ?? '';
        return {
            pressed: Array.from(document.querySelectorAll(
                '#testController .test-native-art [data-test-button].pressed'),
                node => node.dataset.testButton),
            ltLabel: text('testLtLabel'), rtLabel: text('testRtLabel'),
            lt: text('testLtValue'), rt: text('testRtValue'),
            zHidden: document.getElementById('testZTrigger')?.hidden !== false,
            z: text('testZValue'), mapping: text('testMapping'),
            rumbleDisabled: Array.from(document.querySelectorAll('[data-test-rumble]'))
                .every(button => button.disabled),
        };
    }""")
    check('APEX5 mapped fixture lights only the mapped standard diagram',
          snapshot['pressed'] == ['0'] and snapshot['mapping'] == f'{group} 固件映射（只读）',
          json.dumps(snapshot, ensure_ascii=False))
    check('APEX5 mapped fixture shows Z but marks independent LT/RT unreadable',
          not snapshot['zHidden'] and snapshot['z'] != '—'
          and '不可读取' in snapshot['ltLabel'] and '不可读取' in snapshot['rtLabel']
          and snapshot['lt'] == '—' and snapshot['rt'] == '—')
    check('APEX5 mapped fixture never enables browser rumble', snapshot['rumbleDisabled'])
    # The actual SVG uses Canvas-style +Y down. The canonical IG response
    # must not be inverted again by the WebUI, on either stick.
    data['mapped'] = mapped_input_fixture('apex-fixture', axes=[0,-1,0,1], group=group, retry_after_ms=16)
    data['mapped']['sampleSequence'] = 1
    wait_until(page, """document.querySelector('#testController .test-native-art [data-stick="0"]').getAttribute('transform') === 'translate(0 -15)' &&
                     document.querySelector('#testController .test-native-art [data-stick="1"]').getAttribute('transform') === 'translate(0 15)'""")
    check('APEX5 mapped Y up/down stays distinct on both actual SVG stick markers',
          page.locator('#testController .test-native-art [data-stick="0"]').get_attribute('transform')=='translate(0 -15)'
          and page.locator('#testController .test-native-art [data-stick="1"]').get_attribute('transform')=='translate(0 15)')
    data['mapped'] = mapped_input_fixture('apex-fixture', axes=[0,1,0,-1], group=group, retry_after_ms=16)
    data['mapped']['sampleSequence'] = 2
    wait_until(page, """document.querySelector('#testController .test-native-art [data-stick="0"]').getAttribute('transform') === 'translate(0 15)' &&
                     document.querySelector('#testController .test-native-art [data-stick="1"]').getAttribute('transform') === 'translate(0 -15)'""")
    check('APEX5 opposite Y updates follow subsequent fresh mapped sample',
          page.locator('#testController .test-native-art [data-stick="0"]').get_attribute('transform')=='translate(0 15)'
          and page.locator('#testController .test-native-art [data-stick="1"]').get_attribute('transform')=='translate(0 -15)')
    data['mapped'] = mapped
    asset = page.request.get(base + artwork) if artwork else None
    dims = image_dimensions(page, artwork) if artwork else None
    photo_scale = 900 / 492
    photo_y = (650 - 340 * photo_scale) / 2
    if local_apex5_art:
        check('APEX5 local OEM photo is served with exact dimensions and SHA-256',
              asset.ok and asset.headers.get('content-type') == 'image/png'
              and len(asset.body()) == 146667
              and hashlib.sha256(asset.body()).hexdigest().upper()
              == '923464E07DABE43A2FEB8B2606337B5A5968B4562B69F3A2730066E6FCF4F320'
              and dims == [492, 340], str(dims))
        check('local-apex5-art class and /apex5-local.png are enabled',
              page.locator('html').evaluate("el => el.classList.contains('local-apex5-art')")
              and page.request.get(base + '/apex5-local.png').status == 200)
    else:
        check('No approved OEM photo: all three views have no image source and show a diagnostic',
              page.locator('#deviceImage').get_attribute('src') is None
              and page.locator('.device-icon img').first.get_attribute('src') is None
              and page.locator('#testController .test-native-art image').get_attribute('href') is None
              and '图片缺失' in page.locator('#liveProduct .model-art-notice').text_content()
              and page.locator('#testModelArtIssue').is_visible()
              and page.locator('#testController .test-native-overlay').first.is_hidden())
    if local_apex5_art:
        wait_until(page, "document.querySelector('#deviceImage')?.naturalWidth > 0 "
                         "&& Array.from(document.querySelectorAll('.device-icon img')).every(img => img.naturalWidth > 0)")
        shared_art = page.evaluate("""() => ({
            device: document.querySelector('#deviceImage')?.getAttribute('src') ?? '',
            deviceDecoded: (document.querySelector('#deviceImage')?.naturalWidth ?? 0) > 0,
            sidebar: Array.from(document.querySelectorAll('.device-icon img'), img => img.getAttribute('src')),
            sidebarDecoded: Array.from(document.querySelectorAll('.device-icon img')).every(img => img.naturalWidth > 0),
            test: document.querySelector('#testController .test-native-art image')?.getAttribute('href') ?? '',
            testBox: (() => {
                const node = document.querySelector('#testController .test-native-art image');
                if (!node) return null;
                const box = node.getBoundingClientRect();
                return {x: node.getAttribute('x'), y: node.getAttribute('y'),
                        width: node.getAttribute('width'), height: node.getAttribute('height'),
                        visible: box.width > 0 && box.height > 0};
            })(),
        })""")
        test_box = shared_art['testBox'] or {}
        check('APEX5 homepage, sidebar and native test share one decoded asset',
              shared_art['device'] == artwork and shared_art['sidebar'] == [artwork]
              and shared_art['test'] == artwork and shared_art['deviceDecoded']
              and shared_art['sidebarDecoded'] and bool(dims)
              and test_box.get('visible') and test_box.get('x') == '0'
              and test_box.get('width') == '900'
              and abs(float(test_box.get('y', 0)) - (photo_y if local_apex5_art else 0)) < 0.001
              and abs(float(test_box.get('height', 0)) - (340 * photo_scale if local_apex5_art else 650)) < 0.001,
              json.dumps(shared_art, ensure_ascii=False))
    if local_apex5_art:
        photo_center = page.locator('#testController .test-native-art [data-test-button="0"]').evaluate("""n => {
            const shape = n.firstElementChild;
            const point = n.ownerSVGElement.createSVGPoint();
            point.x = shape.cx ? shape.cx.baseVal.value : shape.x.baseVal.value + shape.width.baseVal.value / 2;
            point.y = shape.cy ? shape.cy.baseVal.value : shape.y.baseVal.value + shape.height.baseVal.value / 2;
            const matrix = n.transform.baseVal.consolidate()?.matrix;
            const p = matrix ? point.matrixTransform(matrix) : point;
            return [p.x, p.y];
        }""")
        check('APEX5 local photo hotspot follows the transformed A center',
              abs(photo_center[0] - 365 * photo_scale) < 0.01
              and abs(photo_center[1] - (photo_y + 130 * photo_scale)) < 0.01,
              str(photo_center))
        hidden_photo = page.evaluate("""() => {
            const shoulder = index => document.querySelector(
                '#testController .test-native-art .test-native-shoulders [data-test-button="' + index + '"]');
            const extra = document.querySelector('#testController .test-native-art .test-native-extra');
            return {
                lt: shoulder(6)?.hasAttribute('hidden') === true,
                rt: shoulder(7)?.hasAttribute('hidden') === true,
                home: document.querySelector('#testController .test-native-art [data-test-button="16"]')?.hasAttribute('hidden') === true,
                m: extra?.hasAttribute('hidden') === true,
                lbVisible: shoulder(4)?.hasAttribute('hidden') === false && shoulder(4).getBoundingClientRect().width > 0,
                rbVisible: shoulder(5)?.hasAttribute('hidden') === false && shoulder(5).getBoundingClientRect().width > 0,
            };
        }""")
        check('APEX5 local photo hides unsupported LT/RT/Home and M hotspots',
              hidden_photo['lt'] and hidden_photo['rt'] and hidden_photo['home']
              and hidden_photo['m'] and hidden_photo['lbVisible'] and hidden_photo['rbVisible'],
              json.dumps(hidden_photo, ensure_ascii=False))
        local_style = page.evaluate("""() => {
            const imageStyle = node => {
                const s = getComputedStyle(node);
                return {opacity: s.opacity, stroke: s.stroke, filter: s.filter, boxShadow: s.boxShadow};
            };
            const hero = document.getElementById('deviceImage');
            const side = document.querySelector('.device-icon img');
            const native = document.querySelector('#testController .test-native-art > image');
            return {
                native: imageStyle(native),
                hero: {radius: getComputedStyle(hero).borderRadius,
                       shadow: getComputedStyle(hero).boxShadow,
                       filter: getComputedStyle(hero).filter,
                       outline: getComputedStyle(hero).outlineStyle},
                side: {radius: getComputedStyle(side).borderRadius,
                       shadow: getComputedStyle(side).boxShadow,
                       filter: getComputedStyle(side).filter,
                       outline: getComputedStyle(side).outlineStyle},
                halo: getComputedStyle(document.querySelector('#liveProduct .product-halo')).display,
            };
        }""")
        clean_stroke = local_style['native']['stroke'] in ('none', '0px', 'rgba(0, 0, 0, 0)')
        clean_framing = lambda value: (
            value['radius'] in ('0px', '0') and value['shadow'] == 'none'
            and value['filter'] == 'none' and value['outline'] in ('none', '0px'))
        check('local APEX5 image has full opacity, no stroke/filter and clean hero/sidebar framing',
              local_style['native']['opacity'] == '1' and clean_stroke
              and local_style['native']['filter'] == 'none'
              and local_style['native']['boxShadow'] == 'none'
              and clean_framing(local_style['hero']) and clean_framing(local_style['side'])
              and local_style['halo'] == 'none', json.dumps(local_style, ensure_ascii=False))
    page.locator('[data-nav][data-route=workspace]:visible').first.click()
    wait_until(page, "!document.querySelector('#workspace').hidden "
                     "&& (document.querySelector('#deviceImage').naturalWidth > 0 || document.querySelector('#deviceImage').hidden)")
    expected_gate = '无线仅支持输入观察' if receiver else '有线输出未就绪'
    check('Fresh mapped input does not unlock hardware; visible reason names transport',
          page.locator('#sessionButton').is_disabled() and expected_gate in page.locator('#sessionButton').inner_text()
          and page.locator('#setupOutputBlockReason').is_visible(), expected_gate)
    page.locator('#liveProduct').screenshot(path=str(out / 'apex5-home.png'))
    page.locator('[data-nav][data-route=gamepad-test]:visible').first.click()
    wait_until(page, "!document.querySelector('#gamepad-test').hidden")
    page.locator('#testController').screenshot(path=str(out / 'apex5-native-test.png'))
    if local_apex5_art:
        # Inject an error into the isolated image; switching models must clear it.
        broken = page.evaluate("""() => {
            const svg=document.querySelector('#testController .test-native-art');
            svg.querySelector('image').dispatchEvent(new Event('error'));
            return !svg.querySelector('image').hasAttribute('href') &&
              svg.querySelector('.test-native-overlay').hasAttribute('hidden') &&
              document.getElementById('testModelArtIssue').textContent.includes('加载失败');
        }""")
        check('An image load failure leaves a readable diagnostic and no stale physical overlays', broken)
    saved_devices = list(scan['devices'])
    ambiguous = {**saved_devices[0], 'brand':'beitong','provider':'beitong','pid':'5125','id':'conflicted-fixture',
                 'modelCode':'PID-5125','name':'北通手柄（型号待确认）','modelIdentityUncertain':True,
                 'art':'kunpeng706d.png','face':None,'hardwareCapabilities':None}
    scan['devices'] = [ambiguous]
    page.evaluate("async () => { const { refreshDevices } = await import('/workspace.js'); await refreshDevices(null, true); }")
    wait_until(page, """document.querySelector('#liveProduct .model-art-notice')?.textContent.includes('PID 5125') &&
        document.querySelector('.device-icon .model-art-notice')?.textContent === '识别异常' &&
        document.querySelector('#testModelArtIssue')?.textContent.includes('PID 5125')""")
    check('Ambiguous shared PID explicitly diagnosed at home/sidebar/test with no src or overlay',
          page.locator('#deviceImage').get_attribute('src') is None and
          page.locator('.device-icon img').first.get_attribute('src') is None and
          page.locator('#testController .test-native-art image').get_attribute('href') is None and
          page.locator('#testController .test-native-art .test-native-overlay').is_hidden())
    # Original mock fixture reinstates the verified device on reconnect below.
    scan['devices'] = []
    page.evaluate("async () => { const { refreshDevices } = await import('/workspace.js'); "
                  "await refreshDevices(null, true); }")
    preview_name = '北通鲲鹏70 6D · 未连接预览／默认示意'
    wait_until(page, "document.querySelector('#testController .test-native-art image')"
                     "?.getAttribute('href') === '/kunpeng706d.png' "
                     f"&& document.querySelector('#testDeviceName')?.textContent === {json.dumps(preview_name)} "
                     "&& !document.querySelector('#testController .test-native-art .pressed, "
                     "#testController .test-native-art .tested')")
    check('APEX5 disconnect restores the unlit 706D preview',
          page.locator('#testDeviceName').inner_text() == preview_name
          and page.locator('#testController .test-native-art .pressed, '
                           '#testController .test-native-art .tested').count() == 0)
    scan['devices'] = [device]
    page.evaluate("async () => { const { refreshDevices } = await import('/workspace.js'); "
                  "await refreshDevices(null, true); }")
    wait_until(page, f"document.querySelector('#testController .test-native-art image')"
                     f"?.getAttribute('href') === {json.dumps(artwork)} "
                     f"&& document.querySelector('#deviceImage')?.getAttribute('src') === {json.dumps(artwork)} "
                     f"&& document.querySelector('.device-icon img')?.getAttribute('src') === {json.dumps(artwork)}")
    check('APEX5 reconnect restores the shared APEX5 artwork',
          page.locator('#testController .test-native-art image').get_attribute('href') == artwork
          and page.locator('#deviceImage').get_attribute('src') == artwork
          and page.locator('.device-icon img').first.get_attribute('src') == artwork)
    # Reconnect first consumes a fresh valid report; waiting can otherwise
    # match the initial placeholder before the newly requested status arrives.
    wait_until(page, f"document.querySelector('#testConnectionState')?.textContent === "
                     f"{json.dumps(group + ' 按键输入已更新（只读）')} "
                     "&& !document.querySelector('#testZTrigger')?.hidden "
                     "&& document.querySelector('#testController .test-native-art [data-test-button=\"0\"].pressed')")
    for report_state, label, marker in [
        ('waiting', f'{group} 等待控制器样本', 'E2E waiting transition'),
        ('disconnected', f'{group} 已断开', 'E2E disconnected transition'),
    ]:
        data['mapped'] = mapped_input_fixture('apex-fixture', state=report_state, group=group)
        data['mapped']['message'] = marker
        # The unique report message proves that the status response (and not a
        # prior generation's waiting placeholder) has reached the renderer.
        wait_until(page, f"document.querySelector('#testConnectionState')?.textContent === {json.dumps(label)} "
                         f"&& document.querySelector('#testDeviceName')?.textContent.includes({json.dumps(marker)}) "
                         "&& document.querySelector('#testZTrigger')?.hidden "
                         "&& !document.querySelector('#testController .test-native-art .pressed, "
                         "#testController .test-native-art .tested')")
        check(f'APEX5 mapped {report_state} state clears diagram and Z',
              page.locator('#testZTrigger').is_hidden()
              and marker in page.locator('#testDeviceName').inner_text()
              and page.locator('#testController .test-native-art .pressed, '
                               '#testController .test-native-art .tested').count() == 0)
    page.close()

# A KP50 layout-only PNG for the browser fixture (not controller artwork).
# It never enters the web assets, source model catalog or player. The exact
# dimensions and unique pixels exercise decoding plus model-specific geometry
# independently of whether the host has the optional official client installed.
def kp50_layout_fixture_png():
    import struct
    import zlib
    width, height = 460, 342
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = []
    for y in range(height):
        row = bytearray([91, 52, 173] * width)
        # Two explicit calibration marks, no hand-drawn controller silhouette.
        if y in (124, 236):
            x = 110 if y == 124 else 174
            row[x * 3:x * 3 + 3] = bytes((241, 170, 25))
        rows.append(b"\0" + row)
    return (b"\x89PNG\r\n\x1a\n" +
            chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)) +
            chunk(b"IDAT", zlib.compress(b"".join(rows), 9)) + chunk(b"IEND", b""))


def check_kp50_artwork_matrix(browser, base, token, check, issues, out, require_absent=False):
    """Same real packaged JS, three deterministic optional-artwork states."""
    from struct import unpack
    asset = "/pad/5149"
    device = dict(id="art-706d", pid="5173", modelCode="KP70C", name="北通鲲鹏70 6D升级款",
                  brand="beitong", art="kunpeng706d.png", transport="usb", channelCount=6,
                  details="KP70C · 20BC:5173", input=True, access="ready", shoulders=True,
                  nativeButtons=True, forceTriggers=True, direct=True,
                  hardwareCapabilities=s6_hardware_capabilities())
    screen = dict(device, id="art-50", pid="5149", modelCode="KP50C", name="鲲鹏50 星穹紫",
                  direct=False, shoulders=False, forceTriggers=False, nativeButtons=False, art=None,
                  hardwareCapabilities=None,
                  face=dict(lx=110, ly=124, rx=283, ry=187, dx=176, dy=186, fx=351, fy=132,
                            step=26, viewX=174, menuX=285, navY=236, homeX=248, homeY=236))
    profile = dict(sourceMode="custom", audioResponse="rhythm", audioSourceExplicit=True,
                   shoulder=True, grip=True, audioGrip=True, trigger=True, channels=[None] * 6)
    status = dict(version="fixture", build="fixture", inputRates=[], activeDevice=None,
                  drivers={}, keepAwake=dict(enabled=False, responding=False),
                  session=dict(state="stopped", running=False, workerActive=False, sessionId=None))
    scan = dict(devices=[device, screen], issue=None)
    data = {"status": status, "session": status["session"], "drivers": {},
            "options": dict(keepAwake=False, startAtLogin=False),
            "audio/default-playback": dict(name="fixture"),
            "audio/processes": [], "audio/render-formats": [], "audio/rear-endpoints": []}
    for target in scan["devices"]:
        pid, did = target["pid"], target["id"]
        data["devices/" + pid + "/profile"] = profile
        data["devices/" + pid + "/presets"] = []
        data["devices/" + pid + "/dualsense"] = dict(gains=[65] * 4, enabled=[True] * 4)
        data["devices/" + pid + "/report-rate?deviceId=" + did] = dict(supported=False)
        data["test/input/" + pid + "?deviceId=" + did] = dict(deviceId=did, available=False)
        data["test/buttons/" + pid + "?deviceId=" + did] = dict(deviceId=did, available=False)
    def fixture_page(art, page_issues):
        screen["art"] = art
        page = new_page(browser, token, viewport={"width":1440,"height":1000})
        attach(page, page_issues)
        page.add_init_script("""navigator.getGamepads=()=>['5173','5149'].map((pid,index)=>({
          id:'Gamepad (Vendor: 20bc Product: '+pid+')',index,mapping:'standard',connected:true,
          axes:[0,0,0,0],buttons:Array.from({length:17},()=>({pressed:false,value:0}))}))""")
        def handle(route):
            req = route.request
            parsed = urllib.parse.urlsplit(req.url)
            if req.method == "GET" and is_device_scan(req.url):
                return route.fulfill(json=scan, headers={"ETag":'"fixture"'})
            path = parsed.path.removeprefix("/api/") + ("?" + parsed.query if parsed.query else "")
            if req.method == "GET" and path in data:
                return route.fulfill(json=data[path], headers={"ETag":'"fixture"'})
            if idle_metadata_fixture(route):
                return
            page_issues.append(f"KP50 fixture blocked unexpected API: {req.method} {path}")
            return route.abort()
        page.route("**/api/**", handle)
        return page
    def select_screen(page):
        page.goto(base + "/release/?test=kp50-art#gamepad-test")
        page.locator("#deviceList .device-row").nth(1).click()
        wait_until(page, """document.querySelectorAll('.device-row')[1]?.getAttribute('aria-current') === 'true' &&
           document.querySelector('#brandModel').textContent.includes('鲲鹏50')""")
    def text_only(page, load_failed=False):
        return page.evaluate("""failed => {
          const hero=document.querySelector('#deviceImage'), row=document.querySelectorAll('.device-icon')[1],
                side=row?.querySelector('img'), svg=document.querySelector('#testController .test-native-art'),
                test=svg?.querySelector('image'), notice=document.querySelector('#testModelArtIssue'),
                detail=document.querySelector('#liveProduct .model-art-notice'),
                mini=row?.querySelector('.model-art-notice');
          const text='型号图片缺失：鲲鹏50 星穹紫。';
          return {pass:!!hero&&hero.hidden&&!hero.hasAttribute('src')&&hero.naturalWidth===0&&
            !!side&&side.hidden&&!side.hasAttribute('src')&&side.naturalWidth===0&&
            !!detail&&!detail.hidden&&detail.textContent===text&&!!mini&&!mini.hidden&&mini.textContent==='无图'&&mini.title===text&&
            !!test&&!test.hasAttribute('href')&&svg.classList.contains('test-no-art')&&
            ['.test-native-overlay','.test-native-shoulders','.test-native-extra'].every(s=>svg.querySelector(s)?.hasAttribute('hidden'))&&
            svg.querySelector('use')?.getAttribute('visibility')==='hidden'&&!!notice&&!notice.hidden&&
            notice.textContent===(failed?'型号图片加载失败，不显示手柄图。':text),
            heroSrc:hero?.getAttribute('src'),heroWidth:hero?.naturalWidth,sideSrc:side?.getAttribute('src'),
            testHref:test?.getAttribute('href'),home:detail?.textContent,sidebar:mini?.textContent,native:notice?.textContent};
        }""", load_failed)
    def wait_text_only(page, load_failed=False):
        deadline = time.monotonic() + 10
        while True:
            result = text_only(page, load_failed)
            if result["pass"] or time.monotonic() >= deadline:
                return result
            page.wait_for_timeout(50)
    def exact_sources(page, expected):
        return page.evaluate("""expected => {
          const hero=document.querySelector('#deviceImage'), side=document.querySelectorAll('.device-icon img')[1],
                native=document.querySelector('#testController .test-native-art image');
          return !!hero&&!!side&&!!native&&hero.getAttribute('src')===expected&&!hero.hidden&&hero.naturalWidth===460&&
              hero.naturalHeight===342&&side.getAttribute('src')===expected&&!side.hidden&&side.naturalWidth===460&&
              side.naturalHeight===342&&native.getAttribute('href')===expected;
        }""", expected)
    # The real host must supply a bounded exact-model image or report absence.
    # APIRequestContext bypasses browser interceptions; the positive fixture
    # below cannot make this actual HTTP assertion pass.
    page = fixture_page(None, issues)
    try:
        response = page.request.get(base + asset)
        body = response.body()
        present = (response.status == 200 and response.headers.get("content-type") == "image/png"
                   and 32 <= len(body) <= 524288 and body.startswith(b"\x89PNG\r\n\x1a\n")
                   and unpack(">II", body[16:24]) == (460, 342))
        check("Optional KP50 host route serves a model PNG or genuine 404, never a placeholder",
              (response.status == 404 if require_absent else (present or response.status == 404)) and
              all(page.request.get(base + path).status == 404 for path in
                  (asset + ".svg", "/public-pad.svg", "/flydigi-apex5-generic.svg")),
              f"actual HTTP {response.status}; {len(body)} bytes; exact-model dimensions={present}")
        omitted = []
        def never_request(route):
            omitted.append(route.request.url)
            return route.abort()
        page.route(base + asset, never_request)
        select_screen(page)
        missing = wait_text_only(page)
        check("Known KP50 without a photo is text-only at home, sidebar and native test",
              missing["pass"] and not omitted, json.dumps(missing, ensure_ascii=False))
        # Navigate back and use the explicitly identified browser picker.
        page.locator("#deviceList .device-row").first.click()
        page.locator("#testDeviceSelect").select_option("1:Gamepad (Vendor: 20bc Product: 5149)")
        missing = wait_text_only(page)
        check("A unique KP50 picker selects the same missing-art physical target without borrowing 706D",
              missing["pass"] and not omitted and page.locator(".device-row").nth(1).get_attribute("aria-current") == "true",
              json.dumps(missing, ensure_ascii=False))
    finally:
        page.close()

    # An advertised URL can fail after discovery. Count only the deliberate
    # GET/image/404 in this separate page. Any other error still fails the gate.
    faults, requests, console_errors = [], [], []
    page = fixture_page("pad/5149", faults)
    def missing_asset(route):
        req = route.request
        if req.method != "GET" or req.url != base + asset or req.resource_type != "image":
            faults.append("unexpected failure-injection request")
            return route.abort()
        requests.append(req.url)
        return route.fulfill(status=404, content_type="text/plain", body="fixture missing")
    page.route(base + asset, missing_asset)
    page.on("console", lambda message: console_errors.append((message.text, message.location.get("url")))
            if message.type == "error" else None)
    try:
        select_screen(page)
        failed = wait_text_only(page, True)
        page.wait_for_timeout(150)
        # Capture the actual failed nodes. A late event is dispatched to
        # *those* nodes after switching to the real bundled 706D image.
        page.evaluate("""()=>{window.__bthPriorArt=[document.querySelector('#deviceImage'),
          document.querySelector('.test-native-art image')];}""")
        page.locator("#deviceList .device-row").first.click()
        wait_until(page, """document.querySelector('#deviceImage').getAttribute('src')==='/kunpeng706d.png'
          && document.querySelector('#deviceImage').naturalWidth>0
          && document.querySelector('.test-native-art image').getAttribute('href')==='/kunpeng706d.png'""")
        prior_event_safe = page.evaluate("""()=>{
          const [oldHero,oldNative]=window.__bthPriorArt; delete window.__bthPriorArt;
          const hero=document.querySelector('#deviceImage'), svg=document.querySelector('.test-native-art'),
                native=svg.querySelector('image');
          if(oldHero===hero||oldNative===native||oldHero.isConnected||oldNative.isConnected)return false;
          oldHero.dispatchEvent(new Event('error'));oldNative.dispatchEvent(new Event('error'));
          return hero.getAttribute('src')==='/kunpeng706d.png'&&!hero.hidden&&hero.naturalWidth>0&&
            native.getAttribute('href')==='/kunpeng706d.png'&&!svg.classList.contains('test-no-art')&&
            !svg.querySelector('.test-native-overlay').hasAttribute('hidden');
        }""")
    finally:
        page.close()
    expected_http = "http 404: " + base + asset
    expected_console = "Failed to load resource: the server responded with a status of 404 (Not Found)"
    check("Stale KP50 photo HTTP 404 clears all three image sources and physical overlays",
          failed["pass"] and bool(requests) and faults.count(expected_http) == len(requests)
          and all(f in (expected_http, "console.error: " + expected_console) for f in faults)
          and faults.count("console.error: " + expected_console) == len(console_errors)
          and all(text == expected_console and url == base + asset for text, url in console_errors),
          json.dumps({"view":failed, "expectedImage404":len(requests), "observedHTTP404":faults.count(expected_http),
                      "consoleCount":len(console_errors), "unexpected": [f for f in faults
                          if f not in (expected_http,"console.error: "+expected_console)]}, ensure_ascii=False))
    check("Late prior-model image errors cannot remove the new exact 706D picture or overlays",
          prior_event_safe, "actual detached HTML/SVG nodes; deterministic modeled event, not a hardware result")

    # Always exercise positive geometry with our test-only calibration pixels.
    # Do not copy the optional installed OEM image or make it a generic fallback.
    page = fixture_page("pad/5149", issues)
    received = []
    pixels = kp50_layout_fixture_png()
    def calibrated_asset(route):
        if route.request.method != "GET" or route.request.url != base + asset or route.request.resource_type != "image":
            issues.append("unexpected KP50 calibration asset request")
            return route.abort()
        received.append(route.request.url)
        return route.fulfill(status=200, content_type="image/png", body=pixels)
    page.route(base + asset, calibrated_asset)
    view_center = """n => {
        const rect = n.firstElementChild, point=n.ownerSVGElement.createSVGPoint();
        point.x=rect.x.baseVal.value+rect.width.baseVal.value/2;
        point.y=rect.y.baseVal.value+rect.height.baseVal.value/2;
        const matrix=n.transform.baseVal.consolidate()?.matrix, p=matrix?point.matrixTransform(matrix):point;
        return [p.x,p.y];
    }"""
    try:
        select_screen(page)
        wait_until(page, """document.querySelector('#deviceImage').naturalWidth===460 &&
            document.querySelectorAll('.device-icon img')[1]?.naturalWidth===460 &&
            document.querySelector('.test-native-art image').getAttribute('href')==='/pad/5149'""")
        # SVGImageElement is the actual tester image, not a parallel probe.
        svg_pixels = """() => {
          const src=document.querySelector('.test-native-art image'), canvas=document.createElement('canvas');
          // A 1px downsample blends the two calibration marks, rounding a
          // channel differently per rasterizer. Sample a patch interior.
          canvas.width=canvas.height=32;const ctx=canvas.getContext('2d');
          try {ctx.drawImage(src,0,0,32,32);}catch{return false;}
          const rgba=ctx.getImageData(16,16,1,1).data;
          return rgba[0]===91&&rgba[1]===52&&rgba[2]===173&&rgba[3]===255;
        }"""
        wait_until(page, svg_pixels)
        check("device thumbnail, tuning and native test use the same 50 front view",
              exact_sources(page, asset) and bool(received) and page.evaluate(svg_pixels)
              and page.locator(".test-native-art use").get_attribute("visibility") == "hidden"
              and not page.locator(".test-native-art .test-native-overlay").evaluate("n=>n.hasAttribute('hidden')"),
              "test-only 460×342 calibration PNG; no OEM or generic asset in the player")
        view_key = page.locator('.test-native-art [data-test-button="8"]')
        center = view_key.evaluate(view_center)
        check("View moves below the display", abs(center[0]-352)<0.01 and abs(center[1]-465.75)<0.01, str(center))
        page.locator("#testController").screenshot(path=str(out / "native-kunpeng50-calibration-fixture.png"))
        page.locator("#deviceList .device-row").first.click()
        wait_until(page, """document.querySelector('#deviceImage').getAttribute('src')==='/kunpeng706d.png'
          && document.querySelector('#deviceImage').naturalWidth>0
          && document.querySelector('.test-native-art image').getAttribute('href')==='/kunpeng706d.png'""")
        check("switching back restores 706D coordinates and direction pad",
              view_key.evaluate(view_center)==[368.5,197.5]
              and page.locator(".test-native-art use").get_attribute("visibility")=="visible"
              and page.locator(".device-icon img").first.get_attribute("src")=="/kunpeng706d.png")
        page.locator("#testDeviceSelect").select_option("1:Gamepad (Vendor: 20bc Product: 5149)")
        wait_until(page, """document.querySelector('#deviceImage').getAttribute('src')==='/pad/5149'
          && document.querySelector('#deviceImage').naturalWidth===460
          && document.querySelector('.test-native-art image').getAttribute('href')==='/pad/5149'""")
        check("unique native test picker follows the same physical target as the sidebar",
              page.locator(".device-row").nth(1).get_attribute("aria-current")=="true"
              and exact_sources(page,asset) and page.evaluate(svg_pixels))
    finally:
        page.close()


def check_706d_ui(page, base, check, out, native):
    # Persist fixture edits in memory only. Never forward a write to hardware.
    device = dict(id='fixture', pid='5173', modelCode='KP70C', name='北通鲲鹏70 6D升级款', art='kunpeng706d.png', transport='usb', channelCount=6,
                  details='KP70C · 20BC:5173', input=True, sessionAttached=False, access='ready', shoulders=True, direct=True,
                  nativeRhythm=True, nativeButtons=True, forceTriggers=True, status='肩键震动 · 握把震动 · 扳机力反馈',
                  hardwareCapabilities=s6_hardware_capabilities(),
                  dsBridge=dict(version=1, policy='S6', eligible=True, reason=None, shoulders=True,
                                triggerKind='force', pulseEmulation=False, motion=True, isolation=True))
    profile = dict(audioResponse='rhythm', audioSourceExplicit=True, shoulder=True, shoulderGain=65, shoulderThreshold=2,
                   grip=True, audioGrip=True, gripGain=50, gripThreshold=5, trigger=True,
                   base=9, kick=30, start=12, frequency=20, sensitivity=100, triggerThreshold=20)
    scan = dict(devices=[], issue='已发现 706D，但控制接口被占用或拒绝访问。')
    data = {'devices/5173/profile': profile, 'devices/5173/presets': [],
            'devices/5173/dualsense': dict(gains=[65]*4, enabled=[True]*4)}
    data['devices/5173/report-rate?deviceId=fixture'] = dict(
        supported=True, rateHz=1000, message='当前基础配置：1000Hz。')
    data['audio/default-playback'] = dict(name='扬声器 (USB 音频设备)')
    data['devices/5173/backup/audio'] = {**profile, 'gripGain': 23, 'triggerThreshold': 0,
        'channels': [None]*4 + [dict(gain=100, kick=0, start=4, base=0, frequency=12,
                                     sensitivity=100, threshold=0), None]}
    writes = []
    ds_writes = []
    live_writes = []
    scan_requests = []
    leaked_scans = []
    live_id = '11111111-1111-1111-1111-111111111111'
    fail_audio = False
    session_calls = []
    idle_session = None
    def handle(route):
        if route.request.method == 'GET' and is_device_scan(route.request.url):
            scan_requests.append(route.request.url)
            return route.fulfill(json=scan, content_type='application/json', headers={'ETag':'"fixture"'})
        if urllib.parse.urlsplit(route.request.url).path == '/api/devices':
            leaked_scans.append(route.request.url)
            return route.abort()
        path = route.request.url.split('/api/')[1]
        if idle_session is not None and route.request.method == 'POST' and path in ('session/start', 'session/stop'):
            payload = route.request.post_data_json
            session_calls.append((path, payload))
            if path == 'session/start':
                ds = payload['mode'] == 'dualsense'
                data['status']['session'].update(state='running', running=True, sessionId=live_id,
                    engine='DualSense 桥接' if ds else 'Rust · 六通道节奏',
                    dualSenseIsolation=payload.get('isolatePhysical',False),
                    dualSenseStage='native-ready' if ds else None, virtualReportRateHz=250 if ds else None)
            else:
                data['status']['session'] = idle_session.copy()
            return route.fulfill(json={})
        if route.request.method == 'PUT' and path == 'devices/5173/dualsense?deviceId=fixture':
            ds_writes.append(route.request.headers.get('if-match'))
            data['devices/5173/dualsense'] = route.request.post_data_json
            return route.fulfill(json=data['devices/5173/dualsense'], headers={'ETag':'"ds-saved"'})
        if route.request.method == 'PUT' and path == 'devices/5173/profile?deviceId=fixture&sessionId=' + live_id:
            live_writes.append(route.request.headers.get('if-match'))
            if len(live_writes) == 3:
                return route.fulfill(body='{', content_type='application/json')
            payload = route.request.post_data_json
            data['devices/5173/profile'] = payload
            data['status']['session']['engine'] = ('Rust · 自适应游戏触觉'
                if payload['audioResponse'] == 'adaptive' else 'Rust · 六通道节奏')
            return route.fulfill(json=payload, headers={'ETag':'"live"'})
        if route.request.method == 'PUT' and path == 'devices/5173/profile?deviceId=fixture':
            writes.append(route.request.headers.get('if-match'))
            data['devices/5173/profile'] = route.request.post_data_json
            return route.fulfill(json=data['devices/5173/profile'], headers={'ETag':'"saved"'})
        if route.request.method != 'GET': return route.abort()
        if fail_audio and path == 'devices/5173/profile':
            return route.fulfill(body='{', content_type='application/json')
        if path in data:
            return route.fulfill(json=data[path], content_type='application/json', headers={'ETag':'"fixture"'})
        # In local safe mode the context guard must inspect unmatched GETs.
        return route.fallback() if local_safe_mode() else route.continue_()
    page.route('**/api/**', handle)
    page.goto(base + '/release/')
    wait_until(page, "document.querySelector('#deviceDetails').textContent.includes('被占用')")
    check('blocked interface remains unavailable', page.locator('#saveProfile').is_disabled()
          and page.locator('#deviceCount').inner_text().strip() == '0 台')
    scan.update(issue='已检测到 USB 接收器。请按 Home 键唤醒手柄，再刷新设备列表。')
    wait_until(page, "document.querySelector('#deviceDetails').textContent.includes('Home')")
    check('standby receiver does not imply a connected controller',
          page.locator('#setupDevice').is_disabled()
          and page.locator('#setupDevice option').inner_text() == '暂无可用手柄'
          and 'Home' in page.locator('#deviceList').text_content())
    data['status'] = page.evaluate("async () => (await import('/api.js')).request('/api/status')")
    data['status']['inputRates'] = [dict(deviceId='fixture', hertz=1000, battery=dict(percent=73, charging=True))]
    scan.update(devices=[device], issue=None)
    wait_until(page, "!document.querySelector('#restoreProfile').disabled")
    check('background scan picks up a returning controller without manual refresh',
          page.locator('#setupDevice').is_enabled() and 'Home' not in page.locator('#deviceDetails').text_content())
    check('connected product uses one photo with the direction pad and no placeholder',
          page.locator('#liveProduct img').is_visible()
          and not page.locator('#liveProduct .product-placeholder').count()
          and page.locator('#liveProduct svg use[href="#kp70-dpad"]').is_visible())
    check('basic hotplug retains previously explicit all-computer audio and motor control', page.locator('#setupMotorTest').is_enabled()
          and page.locator('#sessionButton').is_enabled() and '全电脑音频' in page.locator('#sessionButton').inner_text() and page.locator('#basicGain').is_visible())
    check('North rhythm with old implicit system and no process cannot start',page.evaluate("""async()=>{
        const {state}=await import('/state.js'); const {applyProfileToForm}=await import('/profile.js');
        const {sourceTargetBlocked,audioSourceScope,renderSession}=await import('/session-view.js');
        const saved=state.profile; let result;
        try { state.profile={...saved,audioSourceExplicit:false};state.audioProcessId='';applyProfileToForm();renderSession(state.session);
          result=sourceTargetBlocked()&&audioSourceScope()==='process'&&document.querySelector('#sessionButton').disabled;
        } finally {state.profile=saved;applyProfileToForm();renderSession(state.session);}
        return result;
    }"""))
    page.locator('#guideOpen').click()
    check('connected device enables guided test', page.locator('#guideTest').is_enabled())
    page.locator('#guideSkip').click()
    link = page.locator('.project-link')
    check('Star opens the project without sharing the control page',
          link.get_attribute('href') == 'https://github.com/Daiyimo/BT-Haptics'
          and link.get_attribute('target') == '_blank'
          and {'noopener', 'noreferrer'} <= set(link.get_attribute('rel').split()))
    for width in (320, 390, 768, 1440):
        page.set_viewport_size(dict(width=width, height=900))
        check(f'Star shares the view switch row at {width}px', link.is_visible()
              and abs(link.bounding_box()['y'] - page.locator('#basicView').bounding_box()['y']) < 10)
        check(f'basic fits {width}px', page.evaluate("document.documentElement.scrollWidth <= innerWidth"))
    wait_until(page, "document.querySelector('.battery-value')?.textContent === '73%'")
    page.screenshot(path=str(out / 'basic.png'), clip=dict(x=0, y=0, width=1440, height=580))
    ds_mode = page.locator('[data-mode=dualsense]')
    check('basic exposes supported run modes', page.locator('[data-mode=audio]').is_visible()
          and ds_mode.is_visible() == native)
    if native:
        idle_session = data['status']['session'].copy()
        data['status']['drivers'].update(previewReady=True, usbControllerCount=1, hidHideInstalled=True, hidHideCliAvailable=True)
        ds_mode.click()
        wait_until(page, "!document.querySelector('#sessionButton').disabled")
        check('basic DS ready without advanced controls', ds_mode.get_attribute('aria-pressed') == 'true'
              and page.locator('#sessionButton').inner_text() == '启动 DualSense 兼容'
              and all(page.locator('#' + name).is_hidden() for name in ('dualsensePanel', 'basicGain', 'basicReset')))
        page.locator('#proView').click()
        check('professional keeps the selected DS mode', page.locator('#dualsensePanel').is_visible()
              and ds_mode.get_attribute('aria-pressed') == 'true')
        page.locator('#basicView').click()
        if not page.evaluate("document.documentElement.classList.contains('bridge-isolated')"):
            toggle = page.locator('#dsIsolation')
            switch = page.locator('#dsIsolationRow .track')
            check('HidHide detected but opt-in only', toggle.is_enabled() and not toggle.is_checked())
            page.locator('#sessionButton').click()
            warning = page.locator('#dsConfirm')
            check('visible pad uses themed confirmation', warning.is_visible()
                  and page.evaluate("document.activeElement.id === 'dsCancel'") and '--isolated' not in warning.inner_text())
            warning.screenshot(path=str(out / 'ds-warning.png'))
            page.keyboard.press('Escape')
            page.locator('#sessionButton').click()
            page.locator('#dsCancel').click()
            check('dismissing the warning sends nothing', not session_calls and warning.is_hidden())
            page.locator('#sessionButton').click()
            page.locator('#dsContinue').click()
            page.locator('#topbarStop').wait_for(state='visible')
            check('explicit non-isolated start', session_calls[-1][1]['isolatePhysical'] is False
                  and toggle.is_disabled() and not toggle.is_checked())
            page.locator('#topbarStop').click()
            page.locator('#topbarStop').wait_for(state='hidden')
            data['status']['drivers'].update(hidHideInstalled=False)
            wait_until(page, "document.querySelector('#dsIsolation').disabled")
            check('missing driver leaves ordinary DS usable', page.locator('#sessionButton').is_enabled()
                  and '尚未安装' in page.locator('#dsIsolationNote').inner_text())
            data['status']['drivers'].update(hidHideInstalled=True, hidHideCliAvailable=False)
            wait_until(page, "document.querySelector('#dsIsolationNote').textContent.includes('命令行')")
            check('HidHide CLI also required', toggle.is_disabled())
            data['status']['drivers'].update(hidHideCliAvailable=True)
            wait_until(page, "!document.querySelector('#dsIsolation').disabled")
            switch.click()
            page.locator('#proView').click()
            check('professional shares isolation choice', toggle.is_checked() and toggle.is_visible())
            page.locator('#basicView').click()
            data['status']['drivers'].update(hidHideCliAvailable=False)
            wait_until(page, "document.querySelector('#sessionButton').disabled")
            check('no silent downgrade when CLI disappears', toggle.is_checked() and toggle.is_enabled())
            data['status']['drivers'].update(hidHideCliAvailable=True)
            wait_until(page, "!document.querySelector('#sessionButton').disabled")
            page.reload()
            wait_until(page, "!document.querySelector('#sessionButton').disabled")
            ds_mode.click()
            check('isolation choice survives reload', toggle.is_checked())
            page.screenshot(path=str(out / 'isolation.png'), clip=dict(x=0,y=0,width=1440,height=635))
        for mode, label in [('dualsense', '停止 DS 兼容'), ('audio', '停止音频震动')]:
            if mode == 'audio':
                page.locator('[data-mode=audio]').click()
            page.locator('#sessionButton').click()
            stop = page.locator('#topbarStop')
            stop.wait_for(state='visible')
            check('basic starts and locks ' + mode, session_calls[-1][1]['mode'] == mode
                  and stop.inner_text() == label and ds_mode.is_disabled()
                  and page.locator('[data-mode=audio]').is_disabled())
            page.locator('.topbar').screenshot(path=str(out / ('topbar-' + mode + '.png')))
            if mode == 'dualsense':
                check('isolated session locks switch without warning', session_calls[-1][1]['isolatePhysical']
                      and page.locator('#dsIsolation').is_disabled() and not page.locator('#dsConfirm').is_visible())
                page.screenshot(path=str(out / 'basic-ds.png'), clip=dict(x=0, y=0, width=1440, height=620))
                preview = page.locator('#dsLightbar')
                session = data['status']['session']
                session['lightbar'] = dict(state='rgb', r=245, g=72, b=84)
                wait_until(page, "document.querySelector('#dsLightbarText').textContent.includes('245,72,84')")
                check('DS preview shows three screen-only zones', preview.is_visible()
                      and '仅屏幕' in preview.inner_text()
                      and preview.locator('i').evaluate_all('els => els.map(e => getComputedStyle(e).backgroundColor)')
                      == ['rgb(245, 72, 84)'] * 3)
                preview.screenshot(path=str(out / 'light-preview.png'))
                session['lightbar'] = dict(state='black')
                wait_until(page, "document.querySelector('#dsLightbarText').textContent.includes('关闭灯条')")
                session['lightbar'] = dict(state='released')
                wait_until(page, "document.querySelector('#dsLightbarText').textContent.includes('已释放')")
                check('release clears the preview', preview.locator('i').first.evaluate(
                    'el => getComputedStyle(el).backgroundColor') == 'rgba(0, 0, 0, 0)')
            else:
                check('audio never requests isolation', 'isolatePhysical' not in session_calls[-1][1] and session_calls[-1][1]['audioSourceScope']=='system'
                      and page.locator('#dsIsolationRow').is_hidden())
            page.set_viewport_size(dict(width=390, height=844))
            check('mobile stop fits ' + mode, page.evaluate("document.documentElement.scrollWidth <= innerWidth")
                  and stop.is_visible())
            stop.click()
            stop.wait_for(state='hidden')
            check('no light preview after stopping ' + mode, page.locator('#dsLightbar').is_hidden())
            check('topbar stops only the selected session ' + mode,
                  session_calls[-1] == ('session/stop', dict(sessionId=live_id)) and ds_mode.is_enabled())
            page.set_viewport_size(dict(width=1440, height=900))
            if mode == 'dualsense' and page.locator('#dsIsolation').is_enabled():
                page.locator('#dsIsolationRow .track').click()
        idle_session = None
    del data['status']
    page.locator('#basicGain').fill('47')
    page.locator('#proView').click()
    check('switching views preserves edits', page.locator('#gripGain').input_value() == '47'
          and page.locator('#saveProfile').is_enabled())
    page.locator('#liveProduct').screenshot(path=str(out / 'connected-706d.png'))
    # Exercise the normal status poll, including disappearance after a session ends.
    data['status'] = page.evaluate("""async () => (await import('/api.js')).request('/api/status')""")
    session = data['status']['session']
    session.update(state='running', running=True, engine='Rust · FH5 遥测', padBound=True)
    session['diagnostics'] = dict(
        peaks=[95,52,0,37,0,67], counts=[8,6,0,4,0,5], reasons=[4,4,2,4,1,6],
        race=dict(speedKmh=148, gear=4, throttle=76, brake=0),
        history=[[max(0, height-abs(i%13-6)*18) for height in [95,52,0,37,0,67]] for i in range(48)])
    panel = page.locator('#outputDiagnostics')
    panel.locator('summary').click(timeout=5000)
    wait_until(page, "document.querySelector('#diagnosticRows').innerText.includes('95%')")
    check('six diagnostic traces separate peaks and press gates', panel.is_visible()
          and panel.locator('canvas').count() == 6 and '等待按下' in panel.inner_text())
    panel.screenshot(path=str(out / 'diagnostics.png'))
    dash = page.locator('#raceDashboard')
    check('live telemetry and disabled response controls', dash.is_visible()
          and page.locator('#raceSpeed').inner_text() == '148'
          and page.locator('#raceGear').inner_text() == '4'
          and page.locator('#raceThrottle').evaluate('el => el.value') == 76
          and page.locator('[data-response]:disabled').count() == 4)
    dash.screenshot(path=str(out / 'telemetry.png'))
    page.set_viewport_size({'width':390,'height':844})
    check('mobile dashboard and traces fit viewport', page.evaluate('document.documentElement.scrollWidth <= innerWidth+1')
          and page.locator('.race-speed svg').bounding_box()['height'] > 65)
    dash.screenshot(path=str(out / 'telemetry-390.png'))
    page.set_viewport_size({'width':1440,'height':1000})
    session['diagnostics']['race'] = None
    wait_until(page, "document.querySelector('#raceSpeed').textContent === '—'")
    check('stale telemetry clears pedals and gear', page.locator('#raceGear').inner_text() == '—'
          and page.locator('#raceThrottle').evaluate('el => el.value') == 0)
    session.update(engine='Rust · Forza 遥测', state='running', nativeTelemetryFormat='fm-sled',
                   nativeTelemetryPort=5310, nativeTelemetry=dict(phase='active', accepted=3, rejected=1))
    wait_until(page, "document.querySelector('#flydigiTelemetryLiveNote').textContent.includes('FM-SLED')")
    check('North typed sled telemetry displays actual port and counts without fictional dashboard',
          '5310' in page.locator('#flydigiTelemetryLiveNote').inner_text()
          and '有效包 3' in page.locator('#flydigiTelemetryLiveNote').inner_text()
          and dash.is_hidden())
    session.update(state='waiting', nativeTelemetry=dict(phase='stale', accepted=3, rejected=2))
    wait_until(page, "document.querySelector('#flydigiTelemetryLiveNote').textContent.includes('遥测已过期')")
    check('North stale telemetry retains observed counts and expires the active label',
          '拒绝 2' in page.locator('#flydigiTelemetryLiveNote').inner_text() and dash.is_hidden())
    del data['status']
    panel.wait_for(state='hidden', timeout=5000)
    check('diagnostics disappear when status has no output data', panel.is_hidden())
    if native:
        page.locator('[data-mode=dualsense]').click()
        isolated = page.evaluate("document.documentElement.classList.contains('bridge-isolated')")
        expected_mode = '隔离预览' if isolated else '原生预览'
        wait_until(page, f"document.querySelector('#dsDriverCheck').textContent.includes('{expected_mode}')")
        check('driver status agrees with selected preview', expected_mode in page.locator('#dualSenseState').inner_text())
        if isolated:
            check('Steam input instructions visible for isolation', 'Steam' in page.locator('#dsIsolationNote').inner_text())
        check('bridge launch reflects controller probe', page.locator('#sessionButton').is_enabled()
              == page.evaluate("async () => (await import('/state.js')).state.drivers.usbControllerCount === 1"))
        device['input'] = False
        device['dsBridge'] = dict(device['dsBridge'], eligible=False, reason='input_unavailable')
        page.locator('#setupRefresh').click()
        wait_until(page, "document.querySelector('#setupPlaybackHint').textContent.includes('XInput')")
        check('missing XInput blocks DS launch', page.locator('#sessionButton').is_disabled())
        device['input'] = True
        device['dsBridge'] = dict(device['dsBridge'], eligible=True, reason=None)
        scan_hits = len(scan_requests)
        page.locator('#setupRefresh').click()
        wait_until(page, "!document.querySelector('#setupRefresh').disabled")
        wait_until(page, "async () => { const {state} = await import('/state.js'); return !state.loading && !state.busy && state.devices.length === 1 && state.devices[0].id === 'fixture' && state.selectedId === 'fixture'; }")
        check('manual refresh hits the 706D fixture scan without leaking to the real server',
              any('activity=1' in url for url in scan_requests[scan_hits:])
              and not leaked_scans and page.locator('#deviceCount').inner_text().strip() == '1 台')
        page.evaluate("""() => {
            window.probePads = [0,1].map(index => ({index, id:"Fixture " + index, connected:true,
                mapping:"standard", buttons:[], axes:index ? [.5,0,0,-.75] : [0,0,0,0]}));
            Object.defineProperty(navigator,'getGamepads',{configurable:true,get:()=>()=>window.probePads});
        }""")
        page.locator('#stickJump').click()
        wait_until(page, "document.querySelector('#probePad').options.length === 3")
        check('stick comparison never guesses a controller', not page.locator('#probePad').input_value())
        previous_save = page.locator('#saveState').inner_text()
        page.locator('#probePad').select_option(index=2)
        wait_until(page, "document.querySelector('#probePair').innerText.includes('50% / 0%')")
        check('selecting a probe leaves settings untouched', page.locator('#saveState').inner_text() == previous_save)
        probe_selection = page.locator('#probePad').input_value()
        page.evaluate("async () => { const {refreshDevices} = await import('/workspace.js'); await refreshDevices(); }")
        wait_until(page, "document.querySelector('#probePair').innerText.includes('50% / 0%')")
        check('same physical target scan preserves selected stick probe',
              bool(probe_selection) and page.locator('#probePad').input_value() == probe_selection)
        check('stick tuning is disabled by default', page.locator('#stick-inner').is_disabled())
        page.locator('#stickEnabled').check()
        page.locator('#stick-limit').fill('80')
        check('static stick probe reflects output ceiling', page.locator('#stickReadout').inner_text() == '50% → 40%')
        wait_until(page, "document.querySelector('#probePair').innerText.includes('0% / -60%')")
        check('live stick input is separate from the curve prediction',
              page.locator('#probePair b').all_text_contents() == ['50% / 0%','40% / 0%','0% / -75%','0% / -60%'])
        page.locator('#stickCompare').screenshot(path=str(out / 'stick-live.png'))
        page.locator('#stickLinked').uncheck()
        page.locator('#stickSide').select_option('1')
        page.locator('#stick-scaleY').fill('50')
        wait_until(page, "document.querySelector('#probePair').innerText.includes('0% / -30%')")
        check('split stick preview only changes right side',
              page.locator('#probePair b').all_text_contents() == ['50% / 0%','40% / 0%','0% / -75%','0% / -30%'])
        page.locator('#stickLinked').check()
        check('relink uses left side',page.locator('#stickSide').is_disabled()
              and page.locator('#stick-scaleY').input_value() == '100')
        page.evaluate("window.probePads = []")
        wait_until(page, "document.querySelector('#probePad').disabled")
        check('unplug clears stick readings', page.locator('#probePair b').all_text_contents() == ['—']*4)
        page.evaluate("delete navigator.getGamepads")
        scan_hits = len(scan_requests)
        page.locator('#setupRefresh').click()
        wait_until(page, "!document.querySelector('#setupRefresh').disabled")
        wait_until(page, "async () => { const {state} = await import('/state.js'); return !state.loading && !state.busy && state.devices.length === 1 && state.devices[0].id === 'fixture' && state.selectedId === 'fixture'; }")
        check('manual refresh keeps the fixture stick tuning enabled and its draft intact',
              any('activity=1' in url for url in scan_requests[scan_hits:])
              and not leaked_scans and page.locator('#stickEnabled').is_checked()
              and page.locator('#stick-limit').input_value() == '80'
              and page.locator('#stickReset').is_enabled()
              and page.locator('#saveProfile').is_enabled())
        page.locator('#stickReset').click()
        page.locator('#stick-inner').fill('12')
        page.locator('#stickLinked').uncheck()
        page.locator('#stickSide').select_option('1')
        check('split restores unsaved right settings',page.locator('#stick-scaleY').input_value() == '50')
        for preset in ['original','turn','action','fight','jump','drift','aim']:
            page.locator('#stickPreset').select_option(preset)
            check(f'stick preset {preset} loaded',page.locator('#stickPreset').input_value() == preset)
        check('aim selects adaptive filter',page.locator('#stickFilter').input_value() == 'euro')
        page.locator('#knotPosition').select_option('3')
        page.locator('#knotToggle').click()
        page.locator('#knotValue').fill('90')
        check('optional point clamped to next knot',page.locator('#knotValue').input_value() == '32')
        page.locator('#knotToggle').click()
        check('deleting a point restores segment', page.locator('#knotValue').is_hidden())
        page.locator('#knotToggle').click()
        page.locator('#knotValue').fill('23')
        page.locator('#lt-inner').fill('15')
        page.locator('#rt-curve').select_option('quick')
        page.locator('#rt-limit').fill('75')
        page.locator('#stickSide').select_option('0')
        check('switching sides preserves both profiles',page.locator('#stick-inner').input_value() == '12'
              and page.locator('#stickFilter').input_value() == 'off')
        page.locator('#dsGain0').fill('38')
        page.locator('#dsMotion').check()
        page.locator('#dsAudioRow .track').click()
        check('Old or newly enabled DS audio needs explicit full-computer authorization',not page.locator('#dsSystemAudio').is_checked())
        page.locator('#dsSystemAudio').check()
        page.locator('#saveProfile').click()
        wait_until(page, "document.querySelector('#saveState').textContent === '配置已保存'")
        check('DS settings save separately with device ID and revision',
              ds_writes == ['"fixture"'] and not writes and data['devices/5173/dualsense']['motionEnabled']
              and data['devices/5173/dualsense']['audioVibration'] and data['devices/5173/dualsense']['audioSourceExplicit']
              and data['devices/5173/dualsense']['gains'] == [38, 65, 65, 65]
              and data['devices/5173/dualsense']['sticks']['inner'] == 12
              and data['devices/5173/dualsense']['sticks']['limit'] == 100)
        sticks = data['devices/5173/dualsense']['sticks']
        check('independent triggers and right knots persisted',sticks['lt']['inner'] == 15
              and sticks['rt']['curve'] == 'quick' and sticks['rt']['limit'] == 75
              and sticks['right']['point3'] == 23 and sticks['right']['dynamic'])
        page.evaluate("async () => (await import('/profile.js')).applyDualSenseToForm()")
        page.locator('#stickSide').select_option('1')
        page.locator('#knotPosition').select_option('3')
        page.locator('#stickProbe').fill('55')
        check('saved side readback and probe do not dirty the profile',
              page.locator('#knotValue').input_value() == '23' and page.locator('#rt-limit').input_value() == '75'
              and page.locator('#saveState').inner_text() == '配置已保存')
        page.locator('[data-mode=audio]').click()
        # Simulate a partial load, then retry without losing the unsaved audio edit.
        page.locator('#gripGain').fill('61')
        page.evaluate("""async () => {
            const {state} = await import('/state.js');
            state.dualSense = null;
            state.profileTags.dualsense = null;
            state.presetTag = null;
        }""")
        page.locator('#setupRefresh').click()
        wait_until(page, "!document.querySelector('#setupRefresh').disabled")
        check('refresh recovers missing DS and presets without discarding audio edits',
              page.locator('#gripGain').input_value() == '61' and page.locator('#saveProfile').is_enabled()
              and page.evaluate("""async () => {
                  const {state} = await import('/state.js');
                  return !!state.presetTag && !!state.profileTags.dualsense && state.dualSense.gains[0] === 38;
              }"""))
    else:
        check("public build keeps DS disabled for 706D", page.locator("[data-mode=dualsense]").is_disabled())
    page.locator('#restoreProfile').click()
    wait_until(page, "document.querySelector('#gripGain').value === '23'")
    check("backup loads as an unsaved edit", page.locator('#saveProfile').is_enabled())
    page.locator('#audioResponse').select_option('adaptive')
    page.locator('#effectRack summary').click()
    page.locator('#rackEnabled').check()
    page.locator('#mixStyle').select_option('competitive')
    page.locator('#fx-gain').fill('72')
    page.locator('#effectRack summary').click()
    page.locator('#audioResponse').select_option('continuous')
    check('continuous mode locks audio grips and hides other channels',
          page.locator('#gripEnabled').is_disabled() and page.locator('#gripSource').is_disabled()
          and page.locator('#shoulderPanel').is_hidden() and page.locator('#triggerPanel').is_hidden()
          and page.evaluate('async () => {const p=(await import("/channels.js")).readProfileFromForm(); return p.grip && p.audioGrip && !p.shoulder && !p.trigger}'))
    page.locator('#audioResponse').select_option('rhythm')
    check('switching back restores native outputs', page.locator('#shoulderEnabled').is_checked()
          and page.locator('#triggerEnabled').is_checked() and page.locator('#gripSource').is_enabled())
    check('rhythm exposes vocal filtering by default', page.locator('#focusEffects').is_visible()
          and page.locator('#focusEffects').is_checked())
    page.locator('#gripSource').select_option('native')
    check('game owns every motor in native mode', page.evaluate("""async () => {
        const p=(await import('/channels.js')).readProfileFromForm();
        return p.grip && !p.audioGrip && !p.trigger && !p.adaptiveTriggers && !p.shoulder;
    }"""))
    check('force preset restores trigger output when game owns grips', page.evaluate("""async () => {
        const {state} = await import('/state.js');
        const saved = structuredClone(state.profile);
        document.getElementById('triggerPreset').value = 'balanced';
        document.getElementById('applyTriggerPreset').click();
        const p = (await import('/channels.js')).readProfileFromForm();
        state.profile = saved;
        (await import('/profile.js')).applyProfileToForm();
        return p.trigger && p.mixGrip && !p.audioGrip && p.triggers.left.strength === 30;
    }"""))
    page.locator('#gripSource').select_option('native')
    page.locator('#gripSource').select_option('split')
    check('split mode reserves grips for the game', page.evaluate("""async () => {
        const p=(await import('/channels.js')).readProfileFromForm();
        return p.mixGrip && p.grip && !p.audioGrip && p.trigger && p.shoulder;
    }"""))
    page.locator('#gripPanel').screenshot(path=str(out / 'split.png'))
    page.locator('#blendEnabled').check()
    page.locator('#blendRatio').fill('73')
    check('mixed audio keeps both weights and requires no adapter', page.evaluate("""async () => {
        const p=(await import('/channels.js')).readProfileFromForm();
        return p.blendEnabled && p.audioGrip && p.adaptiveShare === 73 && !p.adapterInput
            && document.querySelector('#rhythmShare').textContent === '27%';
    }"""))
    page.locator('#audioBlend').screenshot(path=str(out / 'mixed.png'))
    page.locator('#gripSource').select_option('audio')
    check('zero trigger threshold survives mode changes', page.locator('#triggerThreshold').input_value() == '0')
    page.locator('#triggerPreset').select_option('rhythm')
    page.locator('#applyTriggerPreset').click()
    strengths = page.locator('#triggerSides [data-field=strength]')
    check('rhythm trigger preset keeps legacy left trigger silent',
          [strengths.nth(i).input_value() for i in range(2)] == ['0', '30'])
    page.locator('#saveProfile').click()
    wait_until(page, "document.querySelector('#saveState').textContent === '配置已保存'")
    check('fixture save sends selected device ID and profile version', writes == ['"fixture"'])
    page.reload()
    page.locator('#proView').click()
    wait_until(page, "document.querySelector('#saveState').textContent === '配置已保存'")
    check('fixture reload preserves independent trigger values and grip gain',
          [strengths.nth(i).input_value() for i in range(2)] == ['0', '30']
          and page.locator('#gripGain').input_value() == '23')
    check('saved audio blend survives reload', page.locator('#blendEnabled').is_checked()
          and page.locator('#blendRatio').input_value() == '73')
    check('saved rack survives inactive mode and reload',page.evaluate("""async () => {
        const {rack}=(await import('/channels.js')).readProfileFromForm();
        return rack.enabled && rack.mixer.duck === 75 && rack.nodes[0].gain === 72;
    }"""))
    page.locator('#applyMusicRhythm').click()
    page.locator('.trigger-common summary').click()
    page.locator('#triggerSensitivity').fill('150')
    page.locator('#triggerThreshold').fill('45')
    page.locator('#channelSelect').select_option('4')
    check('music preset follows shared response', page.locator('#channelSensitivity').input_value() == '150'
          and page.locator('#channelThreshold').input_value() == '45')
    page.locator('#channelSensitivity').fill('96')
    check('independent response indicates affected side', '只影响右' in page.locator('#triggerResponseScope').inner_text())
    page.locator('#followTriggerResponse').click()
    check('relink preserves curves', page.locator('#channelSensitivity').input_value() == '150'
          and page.evaluate('async () => (await import("/channels.js")).readProfileFromForm().channels.slice(4).every(c=>c.followTriggerResponse && c.curve[0]===85)'))

    if not native:
        return
    fail_audio = True
    page.reload()
    page.locator('#proView').click()
    wait_until(page, "async () => !!(await import('/state.js')).state.dualSense")
    page.locator('[data-mode=dualsense]').click()
    page.locator('#dsGain0').fill('64')
    check('DS edits stay saveable when audio settings fail',
          page.locator('#saveProfile').is_enabled() and page.locator('#saveState').inner_text() == '有未保存修改')
    fail_audio = False
    page.locator('#setupRefresh').click()
    wait_until(page, "async () => !!(await import('/state.js')).state.profile")
    check('refresh preserves pending DS gain', page.locator('#dsGain0').input_value() == '64')
    page.locator('#saveProfile').click()
    wait_until(page, "document.querySelector('#saveState').textContent === '配置已保存'")
    check('only DS gain saved after partial read', data['devices/5173/dualsense']['gains'][0] == 64
          and len(ds_writes) == 2 and len(writes) == 1)

    # Use two mock receivers, real browser rendering and a separate mapped game input.
    second = dict(device, pid='5174', id='second', details='KP70C · 20BC:5174',
                  hardwareCapabilities=s6_hardware_capabilities('5174'))
    scan['devices'].append(second)
    data['status'] = page.request.get(base + '/api/status', headers={
        'X-BT-Haptics-Token': page.evaluate("sessionStorage.getItem('bth-api-token')")}).json()
    data['status']['inputRates'] = [
        dict(deviceId='second', hertz=500, battery=dict(percent=0, charging=False)),
        dict(deviceId='fixture', hertz=1000, battery=dict(percent=73, charging=True))]
    for target, mask in [(device, 2), (second, 16)]:
        pid, key = target['pid'], target['id']
        data[f'test/buttons/{pid}?deviceId={key}'] = buttons_fixture(
            key, mask=mask, buttons=1, axes=[0, 0, 0, 0], triggers=[0, 0],
            last_valid_age_ms=0, retry_after_ms=100)
        for name in ('profile', 'dualsense', 'presets'):
            data[f'devices/{pid}/{name}'] = data[f'devices/5173/{name}']
        data[f'devices/{pid}/report-rate?deviceId={key}'] = dict(
            supported=True, rateHz=1000, message='当前基础配置：1000Hz。')
    data['devices/fixture/serial'] = dict(serial='SIM-ONE')
    data['devices/second/serial'] = dict(serial='SIM-TWO')
    data['test/input/5174?deviceId=second'] = dict(deviceId='second', available=False)
    data['test/input/5173?deviceId=fixture'] = dict(deviceId='fixture', available=True, buttons=2,
        axes=[0.5,0,0,0], triggers=[0,128])
    page.add_init_script("""if (location.search.includes('test=direct')) navigator.getGamepads=()=>[]""")
    data['test/buttons/5173?deviceId=fixture'].update(mask=0, buttons=0)
    page.goto(base + '/release/?test=direct#gamepad-test')
    wait_until(page, "document.querySelector('#testMapping').textContent === '本机 XInput'")
    wait_until(page, "document.querySelector('#testButtons .pressed strong')?.textContent === 'B'")
    check('test immediately uses local input before browser activation and audio startup',
          page.locator('#testConnectionState').inner_text() == '手柄已连接'
          and page.locator('#testRtValue').inner_text() == '50.2%'
          and '0.500' in page.locator('#testLeftAxes').inner_text()
          and page.locator('#testButtons .pressed strong').first.inner_text() == 'B')
    check('idle XInput B and RT stay in the button list without lighting the physical diagram',
          page.locator('#testRtValue').inner_text() == '50.2%'
          and not page.locator('.test-native-art .pressed').count())
    data['test/input/5173?deviceId=fixture'].update(buttons=0, triggers=[0,0])
    wait_until(page, "!document.querySelector('#testButtons .pressed')")
    check('idle XInput release retains history without stuck highlights',
          not page.locator('.test-native-art .pressed').count()
          and not page.locator('#testButtons .pressed').count())
    data['test/input/5173?deviceId=fixture'] = dict(available=False)
    # The XInput and physical reports are independent requests. Stage the race that
    # used to fail: XInput disappears while the previous physical report is still valid.
    phase_snapshot = wait_for_tester(
        page,
        lambda s: s['mapping'] == '物理输入' and s['physicalState'] == 'valid',
        'XInput loss before the next physical report')
    check('XInput loss is observed before the independent physical report refreshes',
          phase_snapshot['lt'] != '100.0%' and '-1.000' not in phase_snapshot['rightAxes'],
          json.dumps(phase_snapshot, ensure_ascii=False))
    report = data['test/buttons/5173?deviceId=fixture'] = buttons_fixture(
        'fixture', mask=0, buttons=0, axes=[0, 0, 0, -1], triggers=[255, 0],
        last_valid_age_ms=0, retry_after_ms=100)
    physical_snapshot = wait_for_tester(
        page,
        lambda s: (s['mapping'] == '物理输入' and s['physicalState'] == 'valid'
                   and s['lt'] == '100.0%' and '-1.000' in s['rightAxes']),
        'fresh physical report with LT 100.0% and right axis -1.000')
    check('physical reports drive the tester when XInput is not ready',
          page.locator('#testLtValue').inner_text() == '100.0%'
          and '-1.000' in page.locator('#testRightAxes').inner_text(),
          json.dumps(physical_snapshot, ensure_ascii=False))
    serials = page.locator('#deviceList .device-serial')
    check('both SNs are hidden by default and no SN remains in tuning',
          serials.count() == 2 and 'SIM-' not in page.locator('#deviceList').inner_text()
          and not page.locator('#deviceSerial').count())
    serials.nth(1).locator('button').click()
    serials.first.locator('button').click()
    wait_until(page, """() => {
        const rows = document.querySelectorAll('#deviceList .device-serial');
        return rows.length === 2
            && rows[0].textContent.includes('SIM-ONE')
            && rows[1].textContent.includes('SIM-TWO');
    }""")
    check('SN requests are per device and leave the first controller selected',
          'SIM-ONE' in serials.first.inner_text() and 'SIM-TWO' in serials.nth(1).inner_text()
          and page.locator('.device-row').first.get_attribute('aria-current') == 'true')
    serials.first.locator('button').click()
    check('hiding one SN preserves the other', 'SIM-ONE' not in serials.first.inner_text()
          and 'SIM-TWO' in serials.nth(1).inner_text())
    page.add_init_script("""if (!location.search.includes('test=busy')) navigator.getGamepads = () => ['20BC:5173', '20BC:5174', 'DualSense'].map((id,index) => ({
        id, index, mapping:'standard', connected:true, axes:[0,0,0,0],
        buttons:Array.from({length:18}, (_,i) => ({pressed: i === [0,1,9][index], value: +(i === [0,1,9][index])}))
    }));""")
    data['test/buttons/5173?deviceId=fixture'].update(mask=2, buttons=1)
    page.goto(base + '/release/?test=multi#gamepad-test')
    wait_until(page, "document.querySelectorAll('[data-mkey-overlay]')[1]?.classList.contains('pressed') && document.querySelector('#testButtons .pressed')")
    check('M2 stays physical and mapped A appears only in game input',
          not page.locator('[data-test-button="0"].pressed').count()
          and page.locator('#testButtons .pressed strong').inner_text() == 'A')
    report = data['test/buttons/5173?deviceId=fixture']
    report.update(mask=0, buttons=(1 << 12) | 1)
    page.locator('.test-native-art [data-test-button="12"].pressed').wait_for()
    report.update(buttons=0)
    page.locator('.test-native-art [data-test-button="12"].tested:not(.pressed)').wait_for()
    check('native diagram retains physical A and Up after release',
          page.locator('.test-native-art [data-test-button="0"].tested:not(.pressed)').count() == 1)
    page.locator('#testReset').click()
    check('reset clears physical marks even with mapped A held',
          not page.locator('.test-native-art .tested').count())
    wait_until(page, "document.querySelector('#testSampleRate').textContent.match(/[0-9] FPS/)")
    report = data['test/buttons/5173?deviceId=fixture'] = buttons_fixture(
        'fixture', state='noReport', last_valid_age_ms=300, retry_after_ms=250)
    wait_until(page, "document.querySelector('#testMultiKeys').dataset.state === 'noReport'")
    check('native physical diagram does not substitute mapped XInput when HID reports fail',
          not page.locator('.test-native-art [data-test-button="0"].pressed').count()
          and page.locator('#testButtons .pressed strong').inner_text() == 'A')
    report = data['test/buttons/5173?deviceId=fixture'] = buttons_fixture(
        'fixture', state='stale', last_valid_age_ms=251, retry_after_ms=0)
    wait_until(page, "document.querySelector('#testMultiKeys').dataset.state === 'stale'")
    check('stale HID reports also keep physical highlights clear while mapped XInput stays visible',
          not page.locator('.test-native-art [data-test-button="0"].pressed').count()
          and page.locator('#testButtons .pressed strong').inner_text() == 'A')
    report = data['test/buttons/5173?deviceId=fixture'] = buttons_fixture(
        'fixture', mask=0, buttons=1, axes=[0, 0, 0, -1], triggers=[255, 0],
        last_valid_age_ms=0, retry_after_ms=100)
    page.locator('.test-native-art [data-test-button="0"].pressed').wait_for()
    report.update(buttons=0)
    page.locator('.test-native-art [data-test-button="0"].tested:not(.pressed)').wait_for()
    check('HID recovery restores physical input without losing mapped test history',
          page.locator('#testButtons .pressed strong').inner_text() == 'A')
    page.evaluate('''() => {
        const pads = navigator.getGamepads();
        pads[0].buttons.forEach((b,i) => { b.pressed = [1,4,13].includes(i); b.value = +b.pressed; });
        navigator.getGamepads = () => pads;
    }''')
    wait_until(page, "document.querySelectorAll('#testButtons .pressed').length === 3")
    check('mapped XInput stays in the button list without lighting the physical diagram',
          page.locator('#testButtons .pressed strong').all_text_contents()[:2] == ['B','LB']
          and not page.locator('.test-native-art [data-test-button].pressed').count())
    report.update(buttons=(1 << 0) | (1 << 1) | (1 << 4))
    wait_until(page, "document.querySelectorAll('.test-native-art [data-test-button].pressed').length === 3")
    report.update(mask=2)
    page.locator('[data-mkey-overlay="1"].pressed').wait_for()
    check('adding M2 does not hide ordinary physical buttons that were already down',
          page.locator('.test-native-art [data-test-button].pressed').count() == 3)
    report.update(mask=0, buttons=0)
    page.evaluate('navigator.getGamepads()[0].buttons.forEach(b => {b.pressed=false; b.value=0})')
    wait_until(page, "!document.querySelector('.test-native-art .pressed') && !document.querySelector('#testButtons .pressed')")
    wait_until(page, """() => {
        const rates = Array.from(document.querySelectorAll('.input-rate-value'), node => node.textContent);
        const batteries = Array.from(document.querySelectorAll('.battery-value'), node => node.textContent);
        const states = Array.from(document.querySelectorAll('.battery-state'), node => node.textContent);
        return rates.length === 2 && rates[0] === '1,000 份/秒' && rates[1] === '500 份/秒'
            && batteries.length === 2 && batteries[0] === '73%' && batteries[1] === '0%'
            && states.length === 2 && states[0] === '充电中' && states[1] === '低电量';
    }""")
    check('Windows HID received-report rates match device IDs and stay separate from browser FPS',
          page.locator('.device-input-rate > span').all_text_contents() == ['Windows HID 收包率', 'Windows HID 收包率']
          and page.locator('.input-rate-value').all_text_contents() == ['1,000 份/秒', '500 份/秒'])
    check('each controller shows its own charge state, including a real zero',
          page.locator('.battery-value').all_text_contents() == ['73%', '0%']
          and page.locator('.battery-state').all_text_contents() == ['充电中', '低电量'])
    page.locator('.device-section').screenshot(path=str(out / 'device-batteries.png'))
    data['status']['inputRates'][0]['battery'] = None
    data['status']['inputRates'][1]['battery'] = dict(percent=90, charging=False)
    wait_until(page, "document.querySelector('.battery-value').textContent === '90%'")
    check('missing battery clears the old level without losing the input rate',
          page.locator('.battery-value').all_text_contents() == ['90%', '暂不可读']
          and page.locator('.battery-state').all_text_contents() == ['', '']
          and page.locator('.input-rate-value').last.inner_text() == '500 份/秒')
    page.locator('#deviceList .device-row').nth(1).click()
    wait_until(page, "document.querySelectorAll('[data-mkey-overlay]')[4]?.classList.contains('pressed')")
    check('switching targets clears M2 and selects the second mapped gamepad',
          not page.locator('[data-mkey-overlay="1"].tested').count()
          and page.locator('#testButtons .pressed strong').inner_text() == 'B')
    page.locator('[data-test-mode=dualsense]').click()
    wait_until(page, "document.querySelector('.test-callout.pressed')")
    check('DS labels match the mapped button on the photo',
          page.locator('.test-callout').count() == 6 and page.locator('.test-callout.pressed').text_content().strip() == 'Options')
    check('images on the connected device page decode',
          page.evaluate("Array.from(document.images).filter(i => i.hasAttribute('src')).every(i => i.complete && i.naturalWidth > 0)"))

    scan['devices'] = [device]
    data['status']['activeDevice'] = device
    data['devices/5173/profile'] = dict(profile, audioGrip=False, mixGrip=True)
    data['status']['session'].update(state='running', running=True, engine='Rust · 六通道节奏',
        sessionId=live_id, playbackEndpoint='system-endpoint', playbackEndpointName='模拟音源')
    page.add_init_script("""window.down = [0,4,13];
        navigator.getGamepads = () => [{id:'Xbox Controller (XInput STANDARD GAMEPAD)',index:0,
        mapping:'standard',connected:true,axes:[0.5,0,0,0],
        buttons:Array.from({length:17}, (_,i) => ({pressed: down.includes(i), value: +down.includes(i)}))}];""")
    page.goto(base + '/release/?test=busy#gamepad-test')
    wait_until(page, "document.querySelectorAll('#testButtons .pressed').length === 3")
    check('generic Xbox name resolves to selected Kunpeng', page.locator('#testDeviceName').inner_text() == device['name'])
    page.evaluate("window.down = []")
    wait_until(page, "!document.querySelector('#testButtons .pressed')")
    check('running session keeps mapped A, LB and Down in the button list without faking physical marks',
          page.locator('#testButtons .tested').count() == 3
          and not page.locator('.test-native-art .pressed').count()
          and page.locator('.test-native-art [data-stick="0"].moved').count() == 1)
    page.locator('#testController').screenshot(path=str(out / 'native-mapped.png'))
    page.locator('[data-nav][data-route=presets]:visible').first.click()
    page.locator('[data-game=dead-cells]').click()
    check('Live concrete game cannot retarget an existing system source',
          not live_writes and page.locator('#audioResponse').input_value()=='rhythm')
    page.locator('[data-nav][data-route=workspace]:visible').first.click()
    page.locator('#proView').click()
    page.locator('#quickMix').select_option('hollow-knight')
    page.locator('#applyQuickMix').click()
    check('Live quick game selection also refuses retargeting',
          not live_writes and page.locator('#audioResponse').input_value()=='rhythm')
    for gain in (42,43,44):
        page.evaluate("""async gain=>{
          const {state}=await import('/state.js');
          const {applyLiveMix}=await import('/profile.js');
          await applyLiveMix({...state.profile,gripGain:gain}, 'same source fixture');
        }""",gain)
    check('Same-source live tuning still saves exact versions and failed save preserves last good form',
          live_writes == ['"fixture"', '"live"', '"live"']
          and page.locator('#gripGain').input_value()=='43'
          and page.locator('#setupPlayback').inner_text()=='模拟音源')
    data['status']['drivers'].update(usbInstalled=True, usbControllerCount=0, hidHideInstalled=True,
                                     hidHideCliAvailable=True)
    page.locator('[data-nav][data-route=drivers]:visible').first.click()
    wait_until(page, "document.querySelector('#usbDriverStatus').textContent.includes('未启用')")
    wait_until(page, "document.querySelector('#reportRateStatus').textContent.includes('1000Hz')")
    check('KP70C report rate setting loads for the selected fixture',
          page.locator('#reportRate').input_value() == '1000')
    wait_until(page, "document.querySelector('#usbDriverStatus').textContent.includes('已安装') && document.querySelector('#hidHideDriverStatus').textContent.includes('已安装')")
    check('driver cards distinguish installed from enabled',
          '已安装' in page.locator('#usbDriverStatus').inner_text()
          and '已安装' in page.locator('#hidHideDriverStatus').inner_text())
    data['status']['drivers'].update(usbControllerCount=1, hidHideInstalled=True, hidHideCliAvailable=False)
    wait_until(page, "document.querySelector('#hidHideDriverStatus').textContent.includes('未找到命令行工具')")
    check('driver cards distinguish USB controller presence from successful attach and explain missing CLI',
          '启动时验证挂接' in page.locator('#usbDriverStatus').inner_text()
          and '修复安装' in page.locator('#hidHideDriverStatus').inner_text())
    data['status']['drivers'].update(usbControllerCount=2, hidHideInstalled=False, hidHideCliAvailable=False)
    wait_until(page, "document.querySelector('#usbDriverStatus').textContent.includes('冲突')")
    check('driver cards update without restarting', '未安装' in page.locator('#hidHideDriverStatus').inner_text())

def check_ds_art(browser, base, token, out, check, issues):
    # A stale launcher tab or a blocked alias must not leave only the control labels.
    for scenario in ('late', 'alias'):
        page = new_page(browser, token, viewport={'width': 1280, 'height': 900})
        attach(page, issues)
        blocked = []
        def unavailable(route):
            blocked.append(route.request.url.split('/')[-1])
            route.fulfill(status=200, content_type='image/png', body=b'')
        if scenario == 'alias':
            page.route('**/ps5.png', unavailable)
        page.goto(base + '/release/')
        wait_until(page, "document.querySelector('#deviceCount').textContent.trim() === '0 台'")
        if scenario == 'late':
            page.route('**/*s5.png', unavailable)
        page.locator('[data-nav][data-route=gamepad-test]:visible').first.click()
        for mode in ('dualsense', 'native', 'dualsense'):
            page.locator(f'button[data-test-mode="{mode}"]').click()
        art = page.locator('#testController .test-ds-photo image')
        art.wait_for(state='visible', timeout=3000)
        decoded = """() => {
            const image = document.querySelector('#testController .test-ds-photo image');
            const ctx = document.createElement('canvas').getContext('2d');
            try { ctx.drawImage(image, 0, 0, 100, 100); } catch { return false; }
            return ctx.getImageData(0,0,100,100).data.filter((v,i) => i%4 === 3 && v > 128).length > 1500;
        }"""
        for _ in range(30):
            if page.evaluate(decoded): break
            page.wait_for_timeout(50)
        page.locator('#testController').screenshot(path=str(out / f'ds-{scenario}.png'))
        check(f'DualSense SVG has decoded pixels after repeated switching ({scenario})',
              page.evaluate(decoded) and blocked == ([] if scenario == 'late' else ['ps5.png']), str(blocked))
        page.close()

def check_navigation(page, check, out):
    routes = {'presets': 'presetsTitle', 'gamepad-test': 'gamepadTestTitle',
              'drivers': 'driversTitle', 'workspace': 'deviceTitle', 'tuning': 'tuning'}
    check('unique document IDs', page.evaluate("""() => {
        const ids = Array.from(document.querySelectorAll('[id]'), n => n.id);
        return new Set(ids).size === ids.length;
    }"""))
    for width, height in [(1440, 1000), (1024, 768), (390, 844)]:
        page.set_viewport_size({'width': width, 'height': height})
        for route, focus in routes.items():
            expected = 'workspace' if route == 'tuning' else route
            link = ('[data-route=tuning]' if route == 'tuning'
                    else f'[data-nav][data-route="{route}"]')
            page.locator(link + ':visible').first.click(timeout=5000)
            page.wait_for_function("id => document.activeElement.id === id", arg=focus, timeout=3000)
            page.evaluate("() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
            state = page.evaluate("""() => ({
                pages: [...document.querySelectorAll('[data-page]:not([hidden])')].map(n => n.id),
                active: [...document.querySelectorAll('[data-nav][aria-current=page]')].map(n => n.dataset.route),
                overflow: document.documentElement.scrollWidth - innerWidth,
                focusVisible: document.activeElement.getBoundingClientRect().top < innerHeight
                    && document.activeElement.getBoundingClientRect().bottom > 0
            })""")
            check(f'{width}px #{route} navigation, focus and page width',
                  state['pages'] == [expected] and set(state['active']) == {expected}
                  and state['focusVisible'] and state['overflow'] <= 1, str(state))
            page.screenshot(path=str(out / f'route-{width}-{route}.png'))
        page.go_back()
        check(f'{width}px browser back', page.url.endswith('#workspace'))
        page.go_forward()
        check(f'{width}px browser forward', page.url.endswith('#tuning'))
        page.locator('[data-nav][data-route=workspace]:visible').first.click()
    page.set_viewport_size({'width': 1440, 'height': 1000})


def check_fh5_idle_telemetry(page, check):
    """Atomic snapshot of displayed and effective non-audio input authority."""
    snap = page.evaluate("""async () => {
        const e = id => document.getElementById(id);
        const visible = n => !!n && n.getClientRects().length > 0 && getComputedStyle(n).visibility !== 'hidden';
        const {audioSourceScope, telemetryTarget} = await import('/session-view.js');
        return {
            format: e('setupTelemetryFormat').value,
            port: e('setupTelemetryPort').value,
            sender: e('setupTelemetrySender').value,
            selectorVisible: visible(e('setupTelemetryRow')),
            oldOutputHidden: !visible(e('setupPlaybackRow')),
            sourceLabel: e('setupPlaybackLabel').innerText,
            hint: e('setupPlaybackHint').innerText,
            dashboardVisible: visible(document.querySelector('#raceSlot #raceDashboard')),
            speed: e('raceSpeed').innerText,
            processHidden: !visible(e('setupProcessRow')),
            dampingHidden: !visible(e('mixDampingField')),
            systemAudioHidden: !visible(e('setupSystemAudioRow')),
            soundSettingsHidden: !visible(e('setupSoundSettings')),
            sessionDisabled: e('sessionButton').disabled,
            scope: audioSourceScope(),
            target: telemetryTarget()
        };
    }""")
    check('FH5 telemetry is opt-in and independent of audio processes',
          snap["selectorVisible"] and snap["format"] == "fh5" and snap["port"] == "5300"
          and snap["sender"] == "0" and snap["oldOutputHidden"]
          and "非音频" in snap["sourceLabel"] and "127.0.0.1:5300" in snap["hint"]
          and snap["dashboardVisible"] and snap["speed"] == "—"
          and snap["processHidden"] and snap["dampingHidden"]
          and snap["systemAudioHidden"] and snap["soundSettingsHidden"] and snap["sessionDisabled"]
          and snap["scope"] == "telemetry"
          and snap["target"] == {"telemetryFormat": "fh5", "telemetryPort": 5300, "telemetrySenderPort": 0},
          json.dumps(snap, ensure_ascii=False))


def run(app_dir: Path, out: Path, public_only=False, bundled=False, local_art=False, local_apex5_art=None, require_no_beitong_art=False):
    app = app_dir / 'BT-Haptics.exe'
    preview = app_dir / 'KunpengBridge.Preview.exe'
    out.mkdir(parents=True, exist_ok=True)
    checks = []
    issues = []
    notes = []
    def check(name, condition, detail=''):
        checks.append({'name': name, 'pass': bool(condition), 'detail': detail})
        print(('PASS ' if condition else 'FAIL ') + name + (' — ' + detail if detail else ''))
        if not condition: raise AssertionError(name + ': ' + detail)
    if local_safe_mode() and os.environ.get("BT_HAPTICS_E2E_DEMO") != "1":
        raise RuntimeError("Local safe E2E requires BT_HAPTICS_E2E_DEMO=1")
    with sync_playwright() as pw:
        browser = pw.chromium.launch(headless=True, executable_path=os.environ.get('BT_CHROME'),
            args=["--disable-gamepad-platform", "--disable-background-networking"] if local_safe_mode() else [])
        data_dir = Path(tempfile.mkdtemp(prefix='profile-', dir=out)).resolve()
        if local_safe_mode():
            # An unplugged controller is not proof that no receiver is present.
            # Seed the isolated test profile before the first player process.
            (data_dir / "app-options.json").write_text(
                json.dumps({"keepAwake": False, "startAtLogin": False}), encoding="utf8")
        with launch(app, [], out, 'release', data_dir) as (base, token):
            # RC19 may serve exact approved pixels from the installed Space Station even
            # without a sidecar. Do not guess from the OS, filename, or the CSS class.
            art_probe = pw.request.new_context()
            try:
                res = art_probe.get(base + '/apex5-local.png')
                digest = hashlib.sha256(res.body()).hexdigest()
                present = res.status == 200 and digest == '923464e07dabe43a2feb8b2606337b5a5968b4562b69f3a2730066e6fcf4f320'
                check('Local OEM route returns only exact approved bytes or 404', present or res.status == 404)
                if local_apex5_art is not None:
                    check('Explicit host artwork expectation matches the served file', local_apex5_art == present)
                actual_host_apex5_art = present
                local_apex5_art = present and not simulate_clean_artwork()
            finally:
                art_probe.dispose()
            check_browser_rumble(browser, base, token, check, issues)
            check_apex5_mapped_ui(
                browser, base, token, check, issues, out, local_apex5_art, 'IG_02', False)
            check_apex5_direct_grip_ui(browser, base, token, check, issues, out)
            check_kp50_artwork_matrix(browser, base, token, check, issues, out, require_absent=require_no_beitong_art)
            context = browser.new_context(viewport={'width': 1440, 'height': 1000})
            page = context.new_page()
            attach(page, issues)
            resp = page.goto(base + '/release/#bth-token=' + token, wait_until='domcontentloaded')
            title = page.title()
            policy = resp.headers.get("content-security-policy", "")
            check("local-only content policy and response headers", "frame-ancestors 'none'" in policy
                  and "script-src 'self'" in policy and "unsafe-inline" not in policy
                  and resp.headers.get("x-content-type-options") == "nosniff"
                  and resp.headers.get("referrer-policy") == "no-referrer")
            wait_until(page, "document.querySelector('#saveState').textContent.includes('仅供演示') && document.querySelector('#deviceCount').textContent.trim() === '0 台'")
            check('launcher token is stored and removed from the page address',
                  page.evaluate("sessionStorage.getItem('bth-api-token')") == token and 'bth-token' not in page.url)
            check('first launch focuses tutorial over basic controls', page.locator('#quickGuide').is_visible()
                  and page.evaluate("document.activeElement.id === 'guideNext'") and not page.locator('#tuning').is_visible())
            page.locator('#quickGuide').screenshot(path=str(out / 'guide.png'))
            for step in range(2, 4):
                page.locator('#guideNext').click()
                check(f'guide step {step}', page.locator('#guideProgress').get_attribute('value') == str(step))
            page.locator('#guideNext').click()
            wait_until(page, "localStorage.getItem('bth-guide-seen') === '1'")
            page.reload()
            wait_until(page, "document.querySelector('#saveState').textContent.includes('仅供演示')")
            check('reload defaults to basic and remembers guide', not page.locator('#quickGuide').is_visible()
                  and page.locator('#basicPanel').is_visible() and not page.locator('#audioPanels').is_visible()
                  and page.locator('.project-link').get_attribute('href') == 'https://github.com/Daiyimo/BT-Haptics')
            page.locator('#guideOpen').click()
            check('guide replays from start', page.locator('#guideProgress').get_attribute('value') == '1')
            page.keyboard.press('Escape')
            page.locator('#proView').click()
            unauth = page.request.get(base + '/api/status')
            invalid_preview = page.request.post(base + '/api/audio/preview', data='{}',
                headers={'X-BT-Haptics-Request':'1','Content-Type':'application/json'})
            check('offline worker requires API token', invalid_preview.status == 401)
            wrong_token = page.request.get(base + '/api/status', headers={'X-BT-Haptics-Token': '0' * len(token)})
            health = page.request.get(base + '/api/health')
            authed = page.request.get(base + '/api/status', headers={'X-BT-Haptics-Token': token})
            check('local API requires the launch token while health stays anonymous',
                  health.status == 200 and unauth.status == 401 and wrong_token.status == 401 and authed.status == 200
                  and unauth.json().get('error') == '缺少或无效的本地访问令牌，请从托盘菜单重新打开配置页面。',
                  f'{health.status}/{unauth.status}/{wrong_token.status}/{authed.status}')
            check('release page loads (HTTP 200)', resp is not None and resp.status == 200, f'{title}')
            check('Kunpeng header uses the tray icon', '北通鲲鹏' in title and
                  page.locator('.brand img').get_attribute('src') == '/app-icon.ico'
                  and page.locator('.brand img').evaluate('img => img.naturalWidth > 0'))
            check('header logo has no white backing or inset', page.locator('.brand img').evaluate(
                "img => getComputedStyle(img).backgroundColor === 'rgba(0, 0, 0, 0)' && getComputedStyle(img).padding === '0px'"))
            check('one module entry, no global helpers', page.evaluate(
                "() => document.scripts.length === 1 && document.scripts[0].type === 'module' "
                "&& !window.state && !window.gameMixes && !window.readProfileFromForm && !window.GamepadTestModel"))
            check('no controller: device count is 0', page.locator('#deviceCount').inner_text().strip() == '0 台')
            check('demo state disables profile save', page.locator('#saveProfile').is_disabled() and '仅供演示' in page.locator('#saveState').inner_text(), page.locator('#saveState').inner_text())
            ds = page.locator('button[data-mode="dualsense"]')
            if bundled:
                preview, = (data_dir / 'ds-bridge').glob('*/KunpengBridge.Preview.exe')
                library = preview.with_name('libVIIPER.dll')
                check('bundled bridge is present with ASB14', preview.stat().st_size > 0 and
                      hashlib.sha256(library.read_bytes()).hexdigest() in {
                          VIIPER_DLL_SHA256})
                check('audio and DualSense are visible in professional configuration', ds.is_visible() and ds.is_enabled()
                      and page.locator('[data-mode=audio]').is_visible())
                ds.click()
                check('DS panel opens in demo without enabling output', page.locator('#dualsensePanel').is_visible()
                      and page.locator('#sessionButton').is_disabled() and page.locator('#saveProfile').is_disabled())
                check('DS setup replaces audio with virtual controller status',
                      '虚拟手柄' in page.locator('#setupPlaybackLabel').inner_text()
                      and not page.locator('#setupSoundSettings').is_visible())
                page.screenshot(path=str(out / '07-dualsense-panel.png'))
                page.locator('#stickTuning summary').click()
                page.locator('#stickEnabled').check()
                page.locator('#stick-quarter').fill('12')
                page.locator('#stickFilter').select_option('euro')
                page.locator('#knotToggle').click()
                for width in (1440,1024,390):
                    page.set_viewport_size({'width':width,'height':1000})
                    check(f'{width}px expanded DS curve fits page', page.evaluate(
                        'document.documentElement.scrollWidth <= innerWidth+1 && document.querySelector("#stickCurve").clientWidth>0'))
                    page.locator('#stickTuning').screenshot(path=str(out / f'sticks-{width}.png'))
                page.set_viewport_size({'width':1440,'height':1000})
                page.locator('#stickEnabled').uncheck()
                page.locator('#stickTuning summary').click()
                page.locator('#setupGamepadTest').click()
                check('DS setup opens the DS test directly',
                      page.locator('[data-test-mode=dualsense]').get_attribute('aria-pressed') == 'true'
                      and page.locator('#testController .test-ds-photo image').is_visible())
                page.locator('[data-test-mode=native]').click()
                page.locator('[data-nav][data-route=workspace]:visible').first.click()
                page.locator('[data-mode=audio]').click()
                if not local_art:
                    check('release uses distributable art and excludes the local JPG',
                          page.request.get(base + '/favicon.svg').body() == (ROOT / 'src/BT-Haptics.Web/tray.ico').read_bytes()
                          and page.locator('#demoProductImage').get_attribute('src') == '/kunpeng706d.png'
                          and page.request.get(base + '/device-kp70c.jpg').status == 404)
                else:
                    check('developer art remains an explicit local-only option',
                          page.locator('#demoProductImage').get_attribute('src') == '/kunpeng706d.png'
                          and page.request.get(base + '/device-kp70c.jpg').status == 200)
            else:
                check('DualSense mode is disabled without device', ds.is_disabled())
            wait_until(page, "document.querySelector('#demoProductImage').complete && document.querySelector('#demoProductImage').naturalWidth > 0", timeout=5000)
            demo_w = page.evaluate("document.querySelector('#demoProductImage').naturalWidth")
            check('706D demo product image renders', demo_w > 100, f'naturalWidth={demo_w}')
            page.screenshot(path=str(out / '01-release-no-device.png'))
            check_navigation(page, check, out)

            check("demo uses 706D force trigger limits", page.locator('#triggerKick').get_attribute('max') == '60')
            page.locator('#previewOpen').click()
            page.locator('#offlinePreview').wait_for(state='visible')
            check('offline preview dialog opens', '不保存改动' in page.locator('#previewNote').inner_text())
            page.locator('#previewPlay').click()
            wait_until(page, "document.querySelector('#previewStatus').textContent.includes('正在模拟')", timeout=5000)
            check('preview play changes status', '正在模拟分区反馈' in page.locator('#previewStatus').inner_text(), page.locator('#previewStatus').inner_text())
            page.screenshot(path=str(out / '02-preview-playing.png'))
            page.locator('#previewStop').click()
            wait_until(page, "document.querySelector('#previewStatus').textContent.includes('预览已停止')", timeout=5000)
            check('preview stop changes status', page.locator('#previewStatus').inner_text() == '预览已停止')
            page.locator('#previewEngine').select_option('dsp')
            page.locator('#previewGame').select_option('pbz')
            page.locator('#previewSignal').select_option('background')
            with page.expect_response("**/api/audio/preview") as trace_response:
                page.locator('#previewPlay').click()
            rows = trace_response.value.json()
            check('Rust preview computes two distinct pulses, then releases without a device',
                  trace_response.value.ok and len(rows) == 220 and max(row[0] for row in rows) > 0
                  and max(row[1] for row in rows) > 0 and rows[-1] == [0]*6)
            wait_until(page, "document.querySelectorAll('#previewMeters canvas').length === 6")
            check('each preview trace shows its actual engine peak',
                  page.locator('#previewMeters small').all_text_contents() ==
                  [f'全程峰值 {max(row[i] for row in rows)}%' for i in range(6)])
            page.locator('#offlinePreview').screenshot(path=str(out / 'rust-preview.png'))
            page.locator('#previewPause').click()
            check('engine preview pause clears meters', page.eval_on_selector_all('#previewMeters meter',
                  'meters => meters.length === 6 && meters.every(m => !m.value)'))
            check('pausing preserves the completed graph', page.locator('#previewMeters canvas').count() == 6)
            page.locator('#previewPlay').click()
            page.locator('#previewSignal').select_option('ramp')
            check('changing inputs clears the previous graph', not page.locator('#previewMeters canvas').count())
            wav = out / 'trial.wav'
            with wave.open(str(wav), 'wb') as f:
                f.setparams((1, 2, 48000, 0, 'NONE', ''))
                f.writeframes(bytes(24000) + b'\x00\x40\x00\xc0' * 480 + bytes(24000))
            page.locator('#previewSignal').select_option('wav')
            page.locator('#previewWav').set_input_files(wav)
            with page.expect_response("**/api/audio/replay") as replay:
                page.locator('#previewPlay').click()
            page.locator('#previewExport').wait_for(state='visible', timeout=8000)
            with page.expect_download() as download:
                page.locator('#previewExport').click()
            lines = download.value.path().read_text().splitlines()
            check('WAV replay and raw six-channel CSV agree', replay.value.ok and len(lines) == 209
                  and lines == replay.value.json()['csv'].splitlines() and 'attackL' in lines[0]
                  and page.locator('#previewMeters canvas').count() == 6)
            page.locator('#previewClose').click()
            # Compare real post-DSP motor commands for one PCM stream across the IPC boundary.
            blends = page.evaluate("""async () => {
                const {request} = await import('/api.js');
                const {demoProfile} = await import('/state.js');
                const audio = new Float32Array(48000);
                for (let i=0; i<24000; i++) if (i%6000 < 900) {
                    audio[2*i] = 0.5*Math.sin(i*0.045);
                    audio[2*i+1] = 0.25*Math.sin(i*0.11);
                }
                let bytes = new Uint8Array(audio.buffer), raw = "";
                for (let i=0; i<bytes.length; i+=16384) raw += String.fromCharCode(...bytes.subarray(i,i+16384));
                const result = [];
                for (const adaptiveShare of [0, 35, 100]) {
                    const profile = {...demoProfile, blendEnabled:true, adaptiveShare, voiceFilter:"off"};
                    const {csv} = await request('/api/audio/replay', {method:'POST',
                        body:JSON.stringify({profile,pcm:btoa(raw)})});
                    result.push(csv.trim().split(String.fromCharCode(10)).slice(1)
                        .flatMap(row => row.split(',').slice(1,7).map(Number)));
                }
                return result;
            }""")
            rhythm, blend, adaptive = blends
            check('real Rust replay blends all six channels from one source', rhythm != adaptive and len(blend) == 1200
                  and blend == [(r*65+a*35+50)//100 for r,a in zip(rhythm, adaptive)])
            previous_response = page.locator('#audioResponse').input_value()
            page.locator('[data-response="adaptive"]').press('Enter')
            check('response tiles update the form from the keyboard', page.locator('#audioResponse').input_value() == 'adaptive'
                  and page.locator('[data-response][aria-pressed=true]').get_attribute('data-response') == 'adaptive')
            page.locator('#engineTrial').click()
            check('engine trial opens current settings without saving', page.locator('#previewEngine').input_value() == 'dsp'
                  and page.locator('#previewGame').input_value() == 'current')
            page.locator('#previewClose').click()
            page.locator('#effectRack summary').click()
            check('old profiles keep the original DSP', not page.locator('#rackEnabled').is_checked())
            page.locator('#rackEnabled').check()
            page.locator('#nodeTarget').select_option('1')
            page.locator('#fx-gain').fill('85')
            page.locator('#rackList button').nth(1).click()
            check('independent node gain and enable', not page.locator('#nodeEnabled').is_checked()
                  and page.locator('#fx-gain').input_value() == '100')
            page.locator('#rackList button').first.click()
            mix = page.locator('#mixStyle')
            check('dynamic mix is opt-in',mix.input_value() == 'off' and page.locator('#mixParams').is_hidden())
            for preset,duck in [('competitive','75'),('immersion','25'),('comfort','55')]:
                mix.select_option(preset)
                check(f'{preset} preserves node settings',page.locator('#fx-duck').input_value() == duck
                      and page.locator('#fx-gain').input_value() == '85')
            mix.select_option('off')
            check('compatible mixing hides dynamics', page.locator('#mixParams').is_hidden())
            mix.select_option('comfort')
            page.locator('#fx-recovery').fill('511')
            check('manual mix selects custom',mix.input_value() == 'custom')
            page.locator('#nodeSolo').click()
            with page.expect_response("**/api/audio/preview") as solo_response:
                page.locator('#previewPlay').click()
            solo_rows = solo_response.value.json()
            check('solo impact routed only to the selected grip pair',
                  max(row[2] for row in solo_rows) > 0 and all(not any(row[:2]+row[4:]) for row in solo_rows))
            page.locator('#previewClose').click()
            check('solo preview preserves the edited rack', page.locator('#fx-gain').input_value() == '85'
                  and page.locator('#rackList button.on').count() == 4)
            for width in (390,1024,1440):
                page.set_viewport_size({'width':width,'height':1000})
                check(f'no rack overflow at {width}px',page.evaluate('document.documentElement.scrollWidth <= innerWidth+1'))
                page.locator('#effectRack').screenshot(path=str(out / f'rack-{width}.png'))
            page.locator('#effectRack summary').click()
            page.locator('#effectControls summary').click()
            page.locator('#mix-impact').fill('45')
            page.locator('#mix-dynamic').check()
            page.locator('#effectControls').screenshot(path=str(out / 'effect-mix.png'))
            page.locator('#audioResponse').select_option('rhythm')
            check('effect mix is hidden in rhythm mode', not page.locator('#effectControls').is_visible())
            page.locator('#audioResponse').select_option('adaptive')
            check('effect mix survives a mode round trip', page.locator('#mix-impact-value').inner_text() == '45%'
                  and page.locator('#mix-dynamic').is_checked())
            check('manual dynamic mix survives audio mode switch',mix.input_value() == 'custom'
                  and page.locator('#fx-recovery').input_value() == '511')
            check('mode round trip restores rack without enabling it elsewhere',
                  page.locator('#rackEnabled').is_checked() and page.locator('#fx-gain').input_value() == '85')
            page.locator('[data-response="forza"]').click()
            check('race mode does not expose audio rack', page.locator('#effectRack').is_hidden())
            check_fh5_idle_telemetry(page, check)
            page.locator('#audioResponse').select_option(previous_response)
            page.locator('#gripGain').fill('77')
            check('six-channel slider changes output', page.locator('#gripGainValue').inner_text() == '77%' and page.locator('#gripGain').input_value() == '77', page.locator('#gripGainValue').inner_text())
            check('save remains blocked in demo after edit', page.locator('#saveProfile').is_disabled())
            status = page.request.get(base + '/bridge-lab/').status
            api404 = page.request.post(base + '/api/session/bridge-loopback', headers={'X-BT-Haptics-Token': token, 'X-BT-Haptics-Request': '1', 'Content-Type': 'application/json'}, data='{}').status
            check('default app exposes no bridge lab', status == 404 and api404 == 404, f'{status}/{api404}')
            icon_links = page.locator('link[rel=icon]')
            check('WebUI declares only the launcher icon for the browser tab',
                  icon_links.count() == 1 and icon_links.first.get_attribute('href') == '/app-icon.ico')
            for pad in ('kunpeng706d.png', 'ds5.png'):
                expected = ROOT / 'src/BT-Haptics.Web/wwwroot' / pad
                check(f'{pad} matches the checked-in image', page.request.get(base + '/' + pad).body() == expected.read_bytes())
            icon = page.request.get(base + icon_links.first.get_attribute('href'))
            check('tab icon bytes match the launcher and tray source',
                  icon.status == 200 and icon.headers.get('content-type') == 'image/x-icon'
                  and icon.body() == (ROOT / 'src/BT-Haptics.Web/tray.ico').read_bytes())
            check('Chromium can decode the actual tab icon', bool(image_dimensions(page, '/app-icon.ico')))
            check('legacy favicon URL also serves the launcher icon',
                  page.request.get(base + '/favicon.ico').body() == icon.body())
            for asset, mime in (('kunpeng706d.png', 'image/png'), ('ds5.png', 'image/png'), ('favicon.svg', 'image/svg+xml' if local_art else 'image/x-icon')):
                rr = page.request.get(base + '/' + asset)
                notes.append({'asset': asset, 'status': rr.status, 'content_type': rr.headers.get('content-type'), 'bytes': len(rr.body())})
                check(asset + ' is served as the expected asset', rr.status == 200 and rr.headers.get('content-type', '').startswith(mime) and len(rr.body()) > (100 if asset.endswith(".svg") else 1000), f"{rr.headers.get('content-type')} {len(rr.body())} bytes")
            page.locator('[data-nav][data-route=drivers]:visible').first.click()
            page.locator('#driversTitle').wait_for(state='visible')
            downloads = page.locator('#dsDriverDownloads')
            if bundled:
                check('DS5 settings expose both direct downloads', downloads.is_visible() and downloads.locator('a[download]').count() == 2)
                for project, repo, tag, filename in (
                    ('usbip-win2', 'vadimgrn/usbip-win2', 'v.0.9.8.1', 'USBip-0.9.8.1-x64.exe'),
                    ('HidHide', 'nefarius/HidHide', 'v1.5.230.0', 'HidHide_1.5.230_x64.exe'),
                ):
                    release = f'https://github.com/{repo}/releases'
                    asset = f'{release}/download/{tag}/{filename}'
                    link = downloads.get_by_role('link', name=re.compile(f'^下载 {project} '))
                    upstream = downloads.get_by_role('link', name=re.compile(f'^查看 {project} '))
                    check(f'{project} links directly to the official x64 installer',
                          link.get_attribute('href') == asset and link.get_attribute('target') is None
                          and upstream.get_attribute('href') == release)
                    # Model the upstream attachment response without fetching or running drivers in CI.
                    page.route(asset, lambda route: route.fulfill(status=200, body='download fixture',
                               headers={'Content-Type':'application/octet-stream',
                                        'Content-Disposition':f'attachment; filename="{filename}"'}))
                    original_url = page.url
                    with page.expect_download() as started:
                        link.click()
                    download = started.value
                    check(f'{project} triggers an attachment without leaving settings',
                          download.suggested_filename == filename and page.url == original_url)
                    page.unroute(asset)
                for width in (320, 390, 768, 1024, 1440):
                    page.set_viewport_size({'width': width, 'height': 1000})
                    check(f'driver actions aligned at {width}px', downloads.evaluate("""panel => {
                        const rect = node => node.getBoundingClientRect();
                        const rows = Array.from(panel.querySelectorAll('.driver-actions'), row =>
                            Array.from(row.querySelectorAll('a'), rect));
                        if (rows.length !== 2 || rows.some(r => r.length !== 2)) return false;
                        const [[a, b], [c, d]] = rows;
                        const near = (x,y) => Math.abs(x-y) < 1;
                        const aligned = (x,y) => near(x.top,y.top) && near(x.height,y.height) && near(x.width,y.width);
                        return aligned(a,b) && aligned(c,d) && near(a.width,c.width)
                            && (near(a.left,c.left) ? c.top > a.bottom : near(a.top,c.top))
                            && rows.flat().every(r => r.left >= rect(panel).left && r.right <= rect(panel).right);
                    }"""))
                    if width == 390:
                        downloads.screenshot(path=str(out / '08-driver-mobile.png'))
                page.mouse.move(1, 1)
                page.evaluate('window.scrollTo(0,0)')
                page.screenshot(path=str(out / '08-driver-downloads.png'))
            else:
                check('driver downloads are not shown without DS5 mode', not downloads.is_visible())
            page.close()
            page = new_page(browser, token, viewport={'width': 1440, 'height': 1000})
            attach(page, issues)
            page.goto(base + '/release/#gamepad-test', wait_until='domcontentloaded')
            wait_until(page, "!document.querySelector('#gamepad-test').hidden", timeout=5000)
            wait_until(page, "document.querySelector('#testController').innerHTML.includes('/kunpeng706d.png')", timeout=5000)
            dims = image_dimensions(page, '/kunpeng706d.png')
            check('native test diagram without a device shows the original 706D preview', bool(dims) and dims[0] > 0, str(dims))
            native_art = page.locator('#testController.unmapped .test-native-art image')
            check('native controller image has no fade even before controller input',
                  native_art.is_visible() and native_art.evaluate("""node => {
                      for (let el = node; el && el.id !== 'gamepad-test'; el = el.parentElement)
                          if (getComputedStyle(el).opacity !== '1') return false;
                      return true;
                  }"""))
            check('native M1-M6 overlay remains in the diagram',
                  page.locator('#testController .test-native-extra [data-mkey-overlay]').count() == 6)
            preview_snapshot = page.evaluate("""() => ({
                name: document.getElementById('testDeviceName')?.textContent ?? '',
                state: document.getElementById('testConnectionState')?.textContent ?? '',
                mapping: document.getElementById('testMapping')?.textContent ?? '',
                marks: document.querySelectorAll('#testController .test-native-art .pressed, #testController .test-native-art .tested').length,
                motorsDisabled: Array.from(document.querySelectorAll('[data-native-motor], [data-test-rumble]')).every(button => button.disabled),
                mkeysUnlit: document.querySelectorAll('#testController .test-native-extra .pressed, #testController .test-native-extra .tested').length == 0,
            })""")
            check('empty native preview is explicitly disconnected and unlit',
                  preview_snapshot['name'] == '北通鲲鹏70 6D · 未连接预览／默认示意'
                  and preview_snapshot['state'] == '未连接预览'
                  and preview_snapshot['mapping'] == '未连接预览'
                  and preview_snapshot['marks'] == 0 and preview_snapshot['mkeysUnlit']
                  and preview_snapshot['motorsDisabled'], json.dumps(preview_snapshot, ensure_ascii=False))
            preview_center = page.locator('#testController .test-native-art [data-test-button="8"]').evaluate("""n => {
                const rect = n.firstElementChild;
                const point = n.ownerSVGElement.createSVGPoint();
                point.x = rect.x.baseVal.value + rect.width.baseVal.value / 2;
                point.y = rect.y.baseVal.value + rect.height.baseVal.value / 2;
                const matrix = n.transform.baseVal.consolidate()?.matrix;
                const p = matrix ? point.matrixTransform(matrix) : point;
                return [p.x, p.y];
            }""")
            check('empty native preview keeps the original 706D View hotspot',
                  abs(preview_center[0] - 368.5) < 0.01 and abs(preview_center[1] - 197.5) < 0.01,
                  str(preview_center))
            page.screenshot(path=str(out / '05-gamepad-native.png'))
            check('DS test mode matches the launch variant', page.locator('button[data-test-mode="dualsense"]').is_visible() == bundled)
            page.close()
            page = new_page(browser, token)
            headers = {'X-BT-Haptics-Token': token, 'X-BT-Haptics-Request':'1', 'Content-Type':'application/json'}
            get_headers = {'X-BT-Haptics-Token': token}
            check('API rejects physical isolation for audio', page.request.post(
                base + '/api/session/start', headers=headers,
                data={'pid':'5173','mode':'audio','deviceId':'fixture','isolatePhysical':True}).status == 400)
            if bundled:
                check('native DS route requires a saved profile revision', page.request.post(
                    base + '/api/session/start', headers=headers,
                    data={'pid': '5173', 'mode': 'dualsense', 'deviceId': 'fixture'}).status == 428)
                check('automatic driver installation stays unavailable', page.request.post(
                    base + '/api/drivers/manage', headers=headers, data={}).status == 404)
            # Product builds cannot expose the separate wireless experiment.
            # Send no device, approval, lease or valid source. The CI runner
            # has no controller; all physical-route checks use doubles.
            for phase in ('prepare', 'start', 'cancel'):
                response = page.request.post(base + '/api/session/receiver-validation/' + phase,
                                             headers=headers, data={})
                check(f'production player exposes no wireless validation {phase} route', response.status == 404)
            check('unavailable wireless validation routes leave the session stopped',
                  page.request.get(base + '/api/session', headers=get_headers).json()['state'] == 'stopped')
            options = page.request.get(base + '/api/options', headers=get_headers)
            check('options return a version', bool(options.headers.get('etag')))
            if local_safe_mode():
                check('local developer E2E pre-disables the real receiver heartbeat',
                      options.json().get('keepAwake') is False)
            else:
                check('receiver heartbeat defaults on', options.json().get('keepAwake') is True)
            for tag, expected in [(None, 428), ('"stale"', 412)]:
                h = {**headers, **({'If-Match':tag} if tag else {})}
                check(f'options reject invalid version with {expected}',
                      page.request.put(base + '/api/options', data='{}', headers=h).status == expected)
            check('import requires a preset version', page.request.post(
                base + '/api/devices/5173/presets/import', data='[]', headers=headers).status == 428)
            for device_id, expected in [(None, 400), ('fixture', 428)]:
                result = page.request.post(base + '/api/session/start', headers=headers,
                    data={'pid': '5173', 'mode': 'audio', 'deviceId': device_id})
                check(f'audio start rejects incomplete target or revision with {expected}', result.status == expected)
            check('invalid starts leave the real session idle',
                  page.request.get(base + '/api/session', headers=get_headers).json()['state'] == 'stopped')
            actual_dir = Path(page.request.get(base + '/api/status', headers=get_headers).json()['profileDirectory'])
            check('test profile is isolated from player settings', actual_dir.resolve() == data_dir)
            updated = {**options.json(), 'theme': 'dark', 'keepAwake': False}
            versioned = {**headers, 'If-Match': options.headers['etag']}
            saved = page.request.put(base + '/api/options', data=updated, headers=versioned)
            check('real options save changes revision', saved.status == 200
                  and saved.headers['etag'] != options.headers['etag'] and saved.json() == updated)
            heartbeat = page.request.get(base + '/api/status', headers=get_headers).json()['keepAwake']
            check('opt-out stops heartbeat', not heartbeat['enabled'] and not heartbeat['responding'])
            check('second window cannot overwrite saved settings', page.request.put(
                base + '/api/options', data=options.json(), headers=versioned).status == 412)
            page.close()
            if public_only:
                page = new_page(browser, token, viewport={'width': 1440, 'height': 1000})
                attach(page, issues)
                check_706d_ui(page, base, check, out, native=False)
                page.close()
        with launch(app, [], out, 'restart', data_dir) as (base, token):
            page = new_page(browser, token)
            restored = page.request.get(base + '/api/options', headers={'X-BT-Haptics-Token': token})
            check('real options survive EXE restart', restored.json() == updated
                  and restored.headers['etag'] == saved.headers['etag'])
            check('receiver heartbeat stays disabled after restart', not page.request.get(
                base + '/api/status', headers={'X-BT-Haptics-Token': token}).json()['keepAwake']['enabled'])
            page.close()
        blocked = data_dir / 'blocked'
        blocked.write_text('file instead of directory', encoding='utf-8')
        failure = subprocess.run([str(app), '--no-browser', '--port', str(free_port())],
                                 env={**os.environ, 'BT_HAPTICS_DATA_DIR': str(blocked)},
                                 capture_output=True, timeout=15,
                                 creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        check('headless startup reports an unusable directory without hanging',
              failure.returncode == 1 and bool(failure.stderr.strip()))
        if not public_only:
            with launch(app, [] if bundled else ['--ds-native-preview', str(preview)], out, 'native-preview', data_dir) as (base, token):
                page = new_page(browser, token, viewport={'width': 1440, 'height': 1000})
                attach(page, issues)
                resp = page.goto(base + '/release/#gamepad-test', wait_until='domcontentloaded')
                wait_until(page, "!document.querySelector('#gamepad-test').hidden", timeout=5000)
                check('native-preview exposes the DS compatibility test mode', page.locator('button[data-test-mode="dualsense"]').is_visible())
                page.locator('button[data-test-mode="dualsense"]').click()
                art = page.locator('#testController .test-ds-photo image')
                art.wait_for(state='visible')
                check('DS5 test diagram keeps the PS5 image on the actual SVG', art.get_attribute('href') == '/ps5.png')
                dims = image_dimensions(page, '/ps5.png')
                check('PS5 image decodes without a connected controller', bool(dims) and dims[0] > 0, str(dims))
                check('DS5 image stays full opacity without controller input', art.evaluate("""node => {
                    for (let el = node; el && el.id !== 'gamepad-test'; el = el.parentElement)
                        if (getComputedStyle(el).opacity !== '1') return false;
                    return true;
                }""") and page.locator('#testController.unmapped .test-ds-photo').is_visible())
                check('DS5 image keeps clean image styling with no fake marks', art.evaluate("""node => {
                    const s = getComputedStyle(node);
                    const stroke = s.stroke === 'none' || s.stroke === '0px' || s.stroke === 'rgba(0, 0, 0, 0)';
                    return s.opacity === '1' && stroke && s.filter === 'none' && s.boxShadow === 'none'
                        && document.querySelectorAll('#testController .test-ds-photo .pressed, '
                            + '#testController .test-ds-photo .tested').length === 0;
                }"""))
                check('PS5 and DS5 image URLs serve identical bytes',
                      page.request.get(base + '/ps5.png').body() == page.request.get(base + '/ds5.png').body())
                page.screenshot(path=str(out / '06-gamepad-ds5.png'))
                page.close()
                check_ds_art(browser, base, token, out, check, issues)
                # Both invocations belong to this isolated test profile. Never consult player data.
                launch_env = {**os.environ, 'BT_HAPTICS_DATA_DIR': str(data_dir)}
                repeated = subprocess.run([str(app), '--no-browser', '--port', base.rsplit(':',1)[1]],
                                          timeout=10, capture_output=True, env=launch_env,
                                          creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
                check('matching launcher accepts a second invocation without replacing the service',
                      repeated.returncode == 0 and page.request.get(base + '/api/status',
                      headers={'X-BT-Haptics-Token': token}).status == 200, str(repeated.returncode))
                second = subprocess.run([str(app), '--no-browser', '--port', base.rsplit(':',1)[1],
                                         '--ds-isolated-preview', str(preview)], timeout=10, capture_output=True, env=launch_env,
                                        creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
                check('isolated launch refuses native tray instance', second.returncode == 2
                      and '托盘' in second.stderr.decode('utf-8'), f'exit={second.returncode}, stderr bytes={len(second.stderr)}')
                page = new_page(browser, token, viewport={'width': 1440, 'height': 1000})
                attach(page, issues)
                check_706d_ui(page, base, check, out, native=True)
                page.close()
            with launch(app, ['--ds-loopback-preview', str(preview)], out, 'bridge', data_dir) as (base, token):
                page = new_page(browser, token, viewport={'width': 1280, 'height': 900})
                attach(page, issues)
                resp = page.goto(base + '/bridge-lab/', wait_until='domcontentloaded')
                wait_until(page, "!document.querySelector('#start').disabled", timeout=15000)
                check('bridge lab page loads', resp is not None and resp.status == 200 and page.title() == 'BT-Haptics 桥接实验', page.title())
                check('bridge lab starts stopped', page.locator('#state').inner_text().strip() == '已停止')
                page.locator('#start').click()
                wait_until(page, "async () => { const r = await fetch('/api/session', {cache:'no-store', headers:{'X-BT-Haptics-Token': sessionStorage.getItem('bth-api-token') || ''}}); const s = await r.json(); return s.state === 'running'; }", timeout=40000)
                wait_until(page, "document.querySelector('#state').innerText.includes('软件回环已就绪')", timeout=5000)
                st = page.evaluate("async () => await (await fetch('/api/session', {cache:'no-store', headers:{'X-BT-Haptics-Token': sessionStorage.getItem('bth-api-token') || ''}})).json()")
                check('software loopback reaches running', st.get('state') == 'running' and st.get('engine') == 'DualSense 桥接实验 · 软件回环', page.locator('#state').inner_text().replace('\n', ' | '))
                page.screenshot(path=str(out / '03-bridge-running.png'))
                page.locator('#stop').click()
                wait_until(page, "async () => { const r = await fetch('/api/session', {cache:'no-store', headers:{'X-BT-Haptics-Token': sessionStorage.getItem('bth-api-token') || ''}}); const s = await r.json(); return s.state === 'stopped'; }", timeout=30000)
                wait_until(page, "document.querySelector('#state').innerText.includes('已确认软件回环退出')", timeout=5000)
                check('software loopback stops and confirms cleanup', '已确认软件回环退出' in page.locator('#state').inner_text(), page.locator('#state').inner_text().replace('\n', ' | '))
                page.screenshot(path=str(out / '04-bridge-stopped.png'))
                native404 = page.request.post(base + '/api/session/bridge-native', headers={'X-BT-Haptics-Token': token, 'X-BT-Haptics-Request': '1', 'Content-Type': 'application/json'}, data='{}').status
                check('loopback lab does not expose native route', native404 == 404, str(native404))
                page.close()
        browser.close()
    # Preserve *every* distinct failure with its count, rather than showing
    # only the first ten repeated background poll errors.
    issue_counts = Counter(re.sub(r"http://127\.0\.0\.1:\d+", "http://loopback", item) for item in issues)
    check('no console errors, page errors, or HTTP errors occurred', len(issues) == 0,
          json.dumps(issue_counts, ensure_ascii=False))
    report = {'time': datetime.now().isoformat(timespec='seconds'), 'candidate': str(app_dir), 'checks': checks, 'issues': issues, 'asset_observations': notes, 'not_verified': ['profile save/reload requires a connected supported controller; state.demo disables save (no hardware)', 'real HID/visual game compatibility not run'], 'summary': 'PASS' if all(c['pass'] for c in checks) else 'FAIL'}
    report['simulated_empty_scan'] = os.environ.get("BT_HAPTICS_E2E_DEMO") == "1"
    report['local_safe'] = local_safe_mode()
    report['actual_host_apex5_art'] = actual_host_apex5_art
    report['simulated_clean_artwork'] = simulate_clean_artwork()
    report['require_actual_no_beitong_art'] = require_no_beitong_art
    if simulate_clean_artwork():
        report['not_verified'].append('clean OEM absence was simulated in the browser only; HTTP probes still record the actual host')
    if local_safe_mode():
        report['not_verified'].append('hardware heartbeat remains disabled from first launch; default-on still asserted by ordinary CI and Rust fake tests')
    report['exe_sha256'] = hashlib.sha256(app.read_bytes()).hexdigest()
    (out / 'report.json').write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding='utf-8')
    print('E2E PASS:', len(checks), 'checks; report', out / 'report.json')
    print('ASSET_OBSERVATIONS', json.dumps(notes, ensure_ascii=False))
    return report

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--candidate', type=Path, default=ROOT / 'artifacts/bridge-web-lab-v8')
    ap.add_argument('--out', type=Path, default=ROOT / 'artifacts/e2e-2026-12-15')
    variants = ap.add_mutually_exclusive_group()
    variants.add_argument('--public-only', action='store_true', help='Run against the public player without a bridge DLL')
    variants.add_argument('--bundled', action='store_true', help='Run against the single-file local DualSense build')
    ap.add_argument("--local-art", action="store_true", help="Expect private art provided by tools/publish-local.ps1 -LocalArtDir")
    ap.add_argument("--local-safe", action="store_true",
                    help="Full developer E2E with isolated heartbeat off and guards against real device/output requests (CI default unchanged)")
    ap.add_argument("--no-local-beitong-art", action="store_true",
                    help="Require the real optional KP50 artwork HTTP route to return 404 on a clean public host")
    ap.add_argument("--simulate-clean-artwork", action="store_true",
                    help="Local-safe browser-only absence scenario; the real host artwork probes remain unchanged")
    art = ap.add_mutually_exclusive_group()
    art.add_argument("--local-apex5-art", dest="local_apex5_art", action="store_true",
                     help="Require the exact approved sidecar or installed Space Station artwork")
    art.add_argument("--no-local-apex5-art", dest="local_apex5_art", action="store_false",
                     help="Require absence of OEM artwork (clean public CI host)")
    ap.set_defaults(local_apex5_art=None)
    args = ap.parse_args()
    if args.local_safe:
        os.environ["BT_HAPTICS_E2E_LOCAL_SAFE"] = "1"
    if args.simulate_clean_artwork:
        if not args.local_safe or args.local_art or args.no_local_beitong_art:
            ap.error("--simulate-clean-artwork requires --local-safe and cannot stand in for a real absent-host expectation")
        os.environ["BT_HAPTICS_E2E_SIMULATE_CLEAN_ARTWORK"] = "1"
    run(args.candidate.resolve(), args.out.resolve(), args.public_only, args.bundled, args.local_art,
        args.local_apex5_art, require_no_beitong_art=args.no_local_beitong_art)

if __name__ == '__main__': main()
