#!/usr/bin/env python3
"""BT-Haptics real-browser E2E smoke (no hardware)."""
from __future__ import annotations
import argparse, json, os, re, socket, subprocess, sys, time, urllib.request
from contextlib import contextmanager
from datetime import datetime
from pathlib import Path
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
PARTIAL = "partial: profile save/reload is blocked without a connected supported controller (state.demo disables save)."

def free_port():
    with socket.socket() as s:
        s.bind(('127.0.0.1', 0))
        return s.getsockname()[1]

def wait_health(base, timeout=30):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            with urllib.request.urlopen(base + '/api/health', timeout=1) as r:
                if r.status == 200: return
        except Exception as e: last = e
        time.sleep(0.25)
    raise RuntimeError(f'health timeout: {last}')

@contextmanager
def launch(executable, extra, out, tag):
    port = free_port()
    log = open(out / f'{tag}-{port}.log', 'w', encoding='utf-8')
    creation = getattr(subprocess, 'CREATE_NO_WINDOW', 0)
    proc = subprocess.Popen([str(executable), '--no-browser', '--port', str(port), *extra], stdout=log, stderr=subprocess.STDOUT, creationflags=creation)
    base = f'http://127.0.0.1:{port}'
    try:
        wait_health(base)
        yield base
    finally:
        if proc.poll() is None:
            proc.terminate()
            try: proc.wait(5)
            except subprocess.TimeoutExpired:
                proc.kill(); proc.wait(5)
        log.close()

def image_dimensions(page, src):
    return page.evaluate("(src) => new Promise(resolve => { const i = new Image(); i.onload = () => resolve([i.naturalWidth, i.naturalHeight]); i.onerror = () => resolve([]); i.src = src; })", src)

def attach(page, issues):
    page.on('console', lambda m: issues.append(f'console.{m.type}: {m.text[:300]}') if m.type == 'error' else None)
    page.on('pageerror', lambda e: issues.append(f'pageerror: {str(e)[:300]}'))
    page.on('response', lambda r: issues.append(f'http {r.status}: {r.url}') if r.status >= 400 else None)

def wait_until(page, expression, timeout=10000):
    # Chromium may enforce CSP on the string eval used by wait_for_function.
    # Evaluate directly over Playwright's protocol without relaxing the page policy.
    deadline = time.monotonic() + timeout / 1000
    while not page.evaluate(expression):
        if time.monotonic() >= deadline:
            raise TimeoutError(expression + " | " + page.locator("body").inner_text()[:350])
        page.wait_for_timeout(50)

def check_706d_ui(page, base, check, native):
    # Mock device data only. Keep the actual bridge status and reject all writes.
    device = dict(id='fixture', pid='5173', modelCode='KP70C', name='706D', art='kunpeng706d.png',
                  details='KP70C · 20BC:5173', input=True, shoulders=True, direct=True,
                  nativeRhythm=True, nativeButtons=True, forceTriggers=True, status='ready')
    profile = dict(audioResponse='rhythm', shoulder=True, shoulderGain=65, shoulderThreshold=2,
                   grip=True, audioGrip=True, gripGain=50, gripThreshold=5, trigger=True,
                   base=9, kick=30, start=12, frequency=20, sensitivity=100, triggerThreshold=20)
    scan = dict(devices=[], issue='已发现 706D，但控制接口被占用或拒绝访问。')
    data = {'devices?details=true': scan, 'devices/5173/profile': profile, 'devices/5173/presets': [],
            'devices/5173/dualsense': dict(gains=[65]*4, enabled=[True]*4)}
    data['devices/5173/backup/audio'] = {**profile, 'gripGain': 23}
    def handle(route):
        path = route.request.url.split('/api/')[1]
        if route.request.method != 'GET': return route.abort()
        if path in data:
            return route.fulfill(json=data[path], content_type='application/json', headers={'ETag':'"fixture"'})
        return route.continue_()
    page.route('**/api/**', handle)
    page.goto(base + '/release/')
    wait_until(page, "document.querySelector('#deviceDetails').textContent.includes('被占用')")
    check('blocked interface remains unavailable', page.locator('#saveProfile').is_disabled()
          and page.locator('#deviceCount').inner_text().strip() == '0 台')
    scan.update(devices=[device], issue=None)
    page.locator('#setupRefresh').click()
    wait_until(page, "!document.querySelector('#restoreProfile').disabled")
    if native:
        page.locator('[data-mode=dualsense]').click()
        wait_until(page, "document.querySelector('#dsDriverCheck').textContent.includes('原生预览')")
        check('driver status agrees with native preview', '原生预览' in page.locator('#dualSenseState').inner_text())
        check('bridge launch reflects controller probe', page.locator('#sessionButton').is_enabled()
              == page.evaluate("async () => (await import('/state.js')).state.drivers.usbControllerCount === 1"))
        page.locator('[data-mode=audio]').click()
    else:
        check("public build keeps DS disabled for 706D", page.locator("[data-mode=dualsense]").is_disabled())
    page.locator('#restoreProfile').click()
    wait_until(page, "document.querySelector('#gripGain').value === '23'")
    check("backup loads as an unsaved edit", page.locator('#saveProfile').is_enabled())
    page.locator('#audioResponse').select_option('continuous')
    check('continuous mode locks audio grips and hides other channels',
          page.locator('#gripEnabled').is_disabled() and page.locator('#gripSource').is_disabled()
          and page.locator('#shoulderPanel').is_hidden() and page.locator('#triggerPanel').is_hidden()
          and page.evaluate('async () => {const p=(await import("/channels.js")).readProfileFromForm(); return p.grip && p.audioGrip && !p.shoulder && !p.trigger}'))
    page.locator('#audioResponse').select_option('rhythm')
    check('switching back restores native outputs', page.locator('#shoulderEnabled').is_checked()
          and page.locator('#triggerEnabled').is_checked() and page.locator('#gripSource').is_enabled())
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

def run(app_dir: Path, out: Path, public_only=False):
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
    with sync_playwright() as pw:
        browser = pw.chromium.launch(headless=True, executable_path=os.environ.get('BT_CHROME'))
        with launch(app, [], out, 'release') as base:
            page = browser.new_page(viewport={'width': 1440, 'height': 1000})
            attach(page, issues)
            resp = page.goto(base + '/release/', wait_until='domcontentloaded')
            title = page.title()
            policy = resp.headers.get("content-security-policy", "")
            check("local-only content policy and response headers", "frame-ancestors 'none'" in policy
                  and "script-src 'self'" in policy and "unsafe-inline" not in policy
                  and resp.headers.get("x-content-type-options") == "nosniff"
                  and resp.headers.get("referrer-policy") == "no-referrer")
            wait_until(page, "document.querySelector('#saveState').textContent.includes('仅供演示') && document.querySelector('#deviceCount').textContent.trim() === '0 台'")
            check('release page loads (HTTP 200)', resp is not None and resp.status == 200, f'{title}')
            check('one module entry, no global helpers', page.evaluate(
                "() => document.scripts.length === 1 && document.scripts[0].type === 'module' "
                "&& !window.state && !window.gameMixes && !window.readProfileFromForm && !window.GamepadTestModel"))
            check('no controller: device count is 0', page.locator('#deviceCount').inner_text().strip() == '0 台')
            check('demo state disables profile save', page.locator('#saveProfile').is_disabled() and '仅供演示' in page.locator('#saveState').inner_text(), page.locator('#saveState').inner_text())
            check('DualSense mode is disabled without device', page.locator('button[data-mode="dualsense"]').is_disabled())
            wait_until(page, "document.querySelector('#demoProductImage').complete && document.querySelector('#demoProductImage').naturalWidth > 0", timeout=5000)
            demo_w = page.evaluate("document.querySelector('#demoProductImage').naturalWidth")
            check('706D demo product image renders', demo_w > 100, f'naturalWidth={demo_w}')
            page.screenshot(path=str(out / '01-release-no-device.png'))

            check("demo uses 706D force trigger limits", page.locator('#triggerKick').get_attribute('max') == '60')
            page.locator('#previewOpen').click()
            page.locator('#offlinePreview').wait_for(state='visible')
            check('offline preview dialog opens', '不保存改动' in page.locator('#previewNote').inner_text())
            page.locator('#previewPlay').click()
            wait_until(page, "document.querySelector('#previewStatus').textContent.includes('正在模拟')", timeout=5000)
            check('preview play changes status', '正在模拟六通道反馈' in page.locator('#previewStatus').inner_text(), page.locator('#previewStatus').inner_text())
            page.screenshot(path=str(out / '02-preview-playing.png'))
            page.locator('#previewStop').click()
            wait_until(page, "document.querySelector('#previewStatus').textContent.includes('预览已停止')", timeout=5000)
            check('preview stop changes status', page.locator('#previewStatus').inner_text() == '预览已停止')
            page.locator('#previewClose').click()
            page.locator('#gripGain').fill('77')
            check('six-channel slider changes output', page.locator('#gripGainValue').inner_text() == '77%' and page.locator('#gripGain').input_value() == '77', page.locator('#gripGainValue').inner_text())
            check('save remains blocked in demo after edit', page.locator('#saveProfile').is_disabled())
            status = page.request.get(base + '/bridge-lab/').status
            api404 = page.request.post(base + '/api/session/bridge-loopback', headers={'X-BT-Haptics-Request': '1', 'Content-Type': 'application/json'}, data='{}').status
            check('default app exposes no bridge lab', status == 404 and api404 == 404, f'{status}/{api404}')
            for asset, mime in (('kunpeng706d.png', 'image/png'), ('ds5.png', 'image/png'), ('favicon.svg', 'image/svg+xml')):
                rr = page.request.get(base + '/' + asset)
                notes.append({'asset': asset, 'status': rr.status, 'content_type': rr.headers.get('content-type'), 'bytes': len(rr.body())})
                check(asset + ' is served as the expected asset', rr.status == 200 and rr.headers.get('content-type', '').startswith(mime) and len(rr.body()) > (100 if asset.endswith(".svg") else 1000), f"{rr.headers.get('content-type')} {len(rr.body())} bytes")
            page.close()
            page = browser.new_page(viewport={'width': 1440, 'height': 1000})
            attach(page, issues)
            page.goto(base + '/release/#gamepad-test', wait_until='domcontentloaded')
            wait_until(page, "!document.querySelector('#gamepad-test').hidden", timeout=5000)
            wait_until(page, "document.querySelector('#testController').innerHTML.includes('kunpeng706d.png')", timeout=5000)
            dims = image_dimensions(page, '/kunpeng706d.png')
            check('native test diagram shows the authorized controller image', bool(dims) and dims[0] > 0, str(dims))
            page.screenshot(path=str(out / '05-gamepad-native.png'))
            check('DS test mode is hidden without bridge-native', not page.locator('button[data-test-mode="dualsense"]').is_visible())
            page.close()
            page = browser.new_page()
            headers = {'X-BT-Haptics-Request':'1', 'Content-Type':'application/json'}
            options = page.request.get(base + '/api/options')
            check('options return a version', bool(options.headers.get('etag')))
            for tag, expected in [(None, 428), ('"stale"', 412)]:
                h = {**headers, **({'If-Match':tag} if tag else {})}
                check(f'options reject invalid version with {expected}',
                      page.request.put(base + '/api/options', data='{}', headers=h).status == expected)
            check('import requires a preset version', page.request.post(
                base + '/api/devices/5173/presets/import', data='[]', headers=headers).status == 428)
            page.close()
            if public_only:
                page = browser.new_page(viewport={'width': 1440, 'height': 1000})
                attach(page, issues)
                check_706d_ui(page, base, check, native=False)
                page.close()
        if not public_only:
            with launch(app, ['--ds-native-preview', str(preview)], out, 'native-preview') as base:
                page = browser.new_page(viewport={'width': 1440, 'height': 1000})
                attach(page, issues)
                resp = page.goto(base + '/release/#gamepad-test', wait_until='domcontentloaded')
                wait_until(page, "!document.querySelector('#gamepad-test').hidden", timeout=5000)
                check('native-preview exposes the DS compatibility test mode', page.locator('button[data-test-mode="dualsense"]').is_visible())
                page.locator('button[data-test-mode="dualsense"]').click()
                wait_until(page, "document.querySelector('#testController').innerHTML.includes('ds5.png')", timeout=5000)
                dims = image_dimensions(page, '/ds5.png')
                check('DS5 test diagram shows the authorized DualSense image', bool(dims) and dims[0] > 0, str(dims))
                page.screenshot(path=str(out / '06-gamepad-ds5.png'))
                page.close()
                second = subprocess.run([str(app), '--no-browser', '--port', base.rsplit(':',1)[1],
                                         '--ds-isolated-preview', str(preview)], timeout=10, capture_output=True,
                                        creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
                check('isolated launch refuses native tray instance', second.returncode == 2
                      and '托盘' in second.stderr.decode('utf-8'))
                page = browser.new_page(viewport={'width': 1440, 'height': 1000})
                attach(page, issues)
                check_706d_ui(page, base, check, native=True)
                page.close()
            with launch(app, ['--ds-loopback-preview', str(preview)], out, 'bridge') as base:
                page = browser.new_page(viewport={'width': 1280, 'height': 900})
                attach(page, issues)
                resp = page.goto(base + '/bridge-lab/', wait_until='domcontentloaded')
                wait_until(page, "!document.querySelector('#start').disabled", timeout=15000)
                check('bridge lab page loads', resp is not None and resp.status == 200 and page.title() == 'BT-Haptics 桥接实验', page.title())
                check('bridge lab starts stopped', page.locator('#state').inner_text().strip() == '已停止')
                page.locator('#start').click()
                wait_until(page, "async () => { const r = await fetch('/api/session', {cache:'no-store'}); const s = await r.json(); return s.state === 'running'; }", timeout=40000)
                wait_until(page, "document.querySelector('#state').innerText.includes('软件回环已就绪')", timeout=5000)
                st = page.evaluate("async () => await (await fetch('/api/session', {cache:'no-store'})).json()")
                check('software loopback reaches running', st.get('state') == 'running' and st.get('engine') == 'DualSense 桥接实验 · 软件回环', page.locator('#state').inner_text().replace('\n', ' | '))
                page.screenshot(path=str(out / '03-bridge-running.png'))
                page.locator('#stop').click()
                wait_until(page, "async () => { const r = await fetch('/api/session', {cache:'no-store'}); const s = await r.json(); return s.state === 'stopped'; }", timeout=30000)
                wait_until(page, "document.querySelector('#state').innerText.includes('已确认软件回环退出')", timeout=5000)
                check('software loopback stops and confirms cleanup', '已确认软件回环退出' in page.locator('#state').inner_text(), page.locator('#state').inner_text().replace('\n', ' | '))
                page.screenshot(path=str(out / '04-bridge-stopped.png'))
                native404 = page.request.post(base + '/api/session/bridge-native', headers={'X-BT-Haptics-Request': '1', 'Content-Type': 'application/json'}, data='{}').status
                check('loopback lab does not expose native route', native404 == 404, str(native404))
                page.close()
        browser.close()
    check('no console errors, page errors, or HTTP errors occurred', len(issues) == 0, json.dumps(issues[:10], ensure_ascii=False))
    report = {'time': datetime.now().isoformat(timespec='seconds'), 'candidate': str(app_dir), 'checks': checks, 'issues': issues, 'asset_observations': notes, 'not_verified': ['profile save/reload requires a connected supported controller; state.demo disables save (no hardware)', 'real HID/visual game compatibility not run'], 'summary': 'PASS' if all(c['pass'] for c in checks) else 'FAIL'}
    (out / 'report.json').write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding='utf-8')
    print('E2E PASS:', len(checks), 'checks; report', out / 'report.json')
    print('ASSET_OBSERVATIONS', json.dumps(notes, ensure_ascii=False))
    return report

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--candidate', type=Path, default=ROOT / 'artifacts/bridge-web-lab-v8')
    ap.add_argument('--out', type=Path, default=ROOT / 'artifacts/e2e-2026-12-15')
    ap.add_argument('--public-only', action='store_true', help='Run against the public player without a bridge DLL')
    args = ap.parse_args()
    run(args.candidate.resolve(), args.out.resolve(), args.public_only)

if __name__ == '__main__': main()
