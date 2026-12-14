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

def run(app_dir: Path, out: Path):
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
        browser = pw.chromium.launch(headless=True)
        with launch(app, [], out, 'release') as base:
            page = browser.new_page(viewport={'width': 1440, 'height': 1000})
            attach(page, issues)
            resp = page.goto(base + '/release/', wait_until='domcontentloaded')
            title = page.title()
            page.wait_for_function("document.querySelector('#deviceCount') && document.querySelector('#deviceCount').textContent.trim() === '0 台'")
            check('release page loads (HTTP 200)', resp is not None and resp.status == 200, f'{title}')
            check('no controller: device count is 0', page.locator('#deviceCount').inner_text().strip() == '0 台')
            check('demo state disables profile save', page.locator('#saveProfile').is_disabled() and '仅供演示' in page.locator('#saveState').inner_text(), page.locator('#saveState').inner_text())
            check('DualSense mode is disabled without device', page.locator('button[data-mode="dualsense"]').is_disabled())
            page.wait_for_function("document.querySelector('#demoProductImage').complete && document.querySelector('#demoProductImage').naturalWidth > 0", timeout=5000)
            demo_w = page.evaluate("document.querySelector('#demoProductImage').naturalWidth")
            check('restored demo product image renders', demo_w > 100, f'naturalWidth={demo_w}')
            page.screenshot(path=str(out / '01-release-no-device.png'))

            page.locator('#previewOpen').click()
            page.locator('#offlinePreview').wait_for(state='visible')
            check('offline preview dialog opens', '不保存改动' in page.locator('#previewNote').inner_text())
            page.locator('#previewPlay').click()
            page.wait_for_function("document.querySelector('#previewStatus').textContent.includes('正在模拟')", timeout=5000)
            check('preview play changes status', '正在模拟六通道反馈' in page.locator('#previewStatus').inner_text(), page.locator('#previewStatus').inner_text())
            page.screenshot(path=str(out / '02-preview-playing.png'))
            page.locator('#previewStop').click()
            page.wait_for_function("document.querySelector('#previewStatus').textContent.includes('预览已停止')", timeout=5000)
            check('preview stop changes status', page.locator('#previewStatus').inner_text() == '预览已停止')
            page.locator('#previewClose').click()
            page.locator('#gripGain').fill('77')
            check('six-channel slider changes output', page.locator('#gripGainValue').inner_text() == '77%' and page.locator('#gripGain').input_value() == '77', page.locator('#gripGainValue').inner_text())
            check('save remains blocked in demo after edit', page.locator('#saveProfile').is_disabled())
            status = page.request.get(base + '/bridge-lab/').status
            api404 = page.request.post(base + '/api/session/bridge-loopback', headers={'X-BT-Haptics-Request': '1', 'Content-Type': 'application/json'}, data='{}').status
            check('default app exposes no bridge lab', status == 404 and api404 == 404, f'{status}/{api404}')
            for asset, mime in (('device-kp70c.jpg', 'image/jpeg'), ('controller-kp70c.png', 'image/png'), ('controller-dualsense.png', 'image/png'), ('favicon.svg', 'image/svg+xml')):
                rr = page.request.get(base + '/' + asset)
                notes.append({'asset': asset, 'status': rr.status, 'content_type': rr.headers.get('content-type'), 'bytes': len(rr.body())})
                check('restored ' + asset + ' is the real asset', rr.status == 200 and rr.headers.get('content-type', '').startswith(mime) and len(rr.body()) > 1000, f"{rr.headers.get('content-type')} {len(rr.body())} bytes")
            page.close()
            page = browser.new_page(viewport={'width': 1440, 'height': 1000})
            attach(page, issues)
            page.goto(base + '/release/#gamepad-test', wait_until='domcontentloaded')
            page.wait_for_function("!document.querySelector('#gamepad-test').hidden", timeout=5000)
            page.wait_for_function("document.querySelector('#testController').innerHTML.includes('controller-kp70c.png')", timeout=5000)
            dims = image_dimensions(page, '/controller-kp70c.png')
            check('native test diagram shows restored controller image', bool(dims) and dims[0] > 0, str(dims))
            page.screenshot(path=str(out / '05-gamepad-native.png'))
            check('DS test mode is hidden without bridge-native', not page.locator('button[data-test-mode="dualsense"]').is_visible())
            page.close()
        with launch(app, ['--ds-native-preview', str(preview)], out, 'native-preview') as base:
            page = browser.new_page(viewport={'width': 1440, 'height': 1000})
            attach(page, issues)
            resp = page.goto(base + '/release/#gamepad-test', wait_until='domcontentloaded')
            page.wait_for_function("!document.querySelector('#gamepad-test').hidden", timeout=5000)
            check('native-preview exposes the DS compatibility test mode', page.locator('button[data-test-mode="dualsense"]').is_visible())
            page.locator('button[data-test-mode="dualsense"]').click()
            page.wait_for_function("document.querySelector('#testController').innerHTML.includes('controller-dualsense.png')", timeout=5000)
            dims = image_dimensions(page, '/controller-dualsense.png')
            check('DS5 test diagram shows restored DualSense image', bool(dims) and dims[0] > 0, str(dims))
            page.screenshot(path=str(out / '06-gamepad-ds5.png'))
            page.close()
        with launch(app, ['--ds-loopback-preview', str(preview)], out, 'bridge') as base:
            page = browser.new_page(viewport={'width': 1280, 'height': 900})
            attach(page, issues)
            resp = page.goto(base + '/bridge-lab/', wait_until='domcontentloaded')
            page.wait_for_function("!document.querySelector('#start').disabled", timeout=15000)
            check('bridge lab page loads', resp is not None and resp.status == 200 and page.title() == 'BT-Haptics 桥接实验', page.title())
            check('bridge lab starts stopped', page.locator('#state').inner_text().strip() == '已停止')
            page.locator('#start').click()
            page.wait_for_function("async () => { const r = await fetch('/api/session', {cache:'no-store'}); const s = await r.json(); return s.state === 'running'; }", timeout=40000)
            page.wait_for_function("document.querySelector('#state').innerText.includes('软件回环已就绪')", timeout=5000)
            st = page.evaluate("async () => await (await fetch('/api/session', {cache:'no-store'})).json()")
            check('software loopback reaches running', st.get('state') == 'running' and st.get('engine') == 'DualSense 桥接实验 · 软件回环', page.locator('#state').inner_text().replace('\n', ' | '))
            page.screenshot(path=str(out / '03-bridge-running.png'))
            page.locator('#stop').click()
            page.wait_for_function("async () => { const r = await fetch('/api/session', {cache:'no-store'}); const s = await r.json(); return s.state === 'stopped'; }", timeout=30000)
            page.wait_for_function("document.querySelector('#state').innerText.includes('已确认软件回环退出')", timeout=5000)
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
    args = ap.parse_args()
    run(args.candidate.resolve(), args.out.resolve())

if __name__ == '__main__': main()
