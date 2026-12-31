"""Browser-only game recognition regression. No game, sound, HID or launcher runs."""
import base64, json, os
from pathlib import Path
from urllib.parse import urlsplit
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
WEB = ROOT / "src/BT-Haptics.Web/wwwroot"
row = {"id":"10:20","pid":10,"name":"fixture.exe","titles":["合成游戏"]}
# Existing project-owned icon; no external game asset is needed.
ico = (WEB.parent / "tray.ico").read_bytes()
world = {"matches":[row], "complete":True, "audio":[], "icon":base64.b64encode(ico).decode()}
writes,errors,unhandled=[],[],[]
def route(r):
    url=urlsplit(r.request.url);p=url.path
    if url.netloc!="127.0.0.1:43210":
        unhandled.append(p);return r.abort()
    if r.request.method!="GET":
        writes.append(p);return r.abort()
    if p.startswith("/api/"):
        if p=="/api/devices": obj={"devices":[],"issue":None}
        elif p=="/api/status": obj={"session":{"state":"stopped","running":False},"activeDevice":None,"inputRates":[],"drivers":{}}
        elif p=="/api/apex-provider/status":obj={"phase":"idle","active":False}
        elif p=="/api/options": obj={"startAtLogin":False,"keepAwake":False}
        elif p=="/api/games/running":obj={"matches":world["matches"],"complete":world["complete"],"catalogCount":1}
        elif p=="/api/audio/processes":obj=world["audio"]
        elif p.startswith("/api/games/process-icon/"):obj={"ico":world["icon"]}
        elif p=="/api/games/flydigi-catalog":obj={"games":[]}
        else:unhandled.append(p);return r.abort()
        return r.fulfill(body=json.dumps(obj),content_type="application/json",headers={"ETag":'"fixture"'})
    name=p.strip("/")
    if name in ("","release"):
        return r.fulfill(body=(WEB/"index.html").read_bytes(),content_type="text/html; charset=utf-8",headers={"Content-Security-Policy":"default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; connect-src 'self'; font-src 'self'; frame-ancestors 'none'; base-uri 'none'"})
    if name in ("app-icon.ico","favicon.ico","favicon.svg"):return r.fulfill(body=ico,content_type="image/x-icon")
    if "/" not in name and name.endswith((".js",".png",".css")) and (WEB/name).is_file():
        return r.fulfill(body=(WEB/name).read_bytes(),content_type={"js":"text/javascript", "png":"image/png","css":"text/css"}[name.rsplit(".",1)[1]])
    if name in ("ps5.png","apex5-local.png"):return r.fulfill(body=(WEB/"ds5.png").read_bytes(),content_type="image/png")
    unhandled.append(p);return r.abort()
def run():
    with sync_playwright() as pw:
        browser=pw.chromium.launch(headless=True,executable_path=os.environ.get("BT_CHROME"),args=["--disable-background-networking","--disable-component-update","--disable-gamepad-platform"])
        page=browser.new_page(viewport={"width":390,"height":844})
        page.add_init_script("Object.defineProperty(navigator,'getGamepads',{value:()=>[]});localStorage.setItem('bth-guide-seen','1')")
        page.on("pageerror",lambda e:errors.append(str(e)));page.route("**/*",route)
        page.goto("http://127.0.0.1:43210/release/#game-detection&bth-token=synthetic-token")
        def wait(id,text):
            try:page.wait_for_function("([i,t])=>document.getElementById(i)?.textContent.includes(t)",arg=[id,text],timeout=6000)
            except Exception as e:raise AssertionError((id,text,page.locator("#game-detection").inner_text(),errors,unhandled)) from e
        def refresh():page.locator("#gameDetectionRefresh").click()
        wait("gameDetectionStatus","唯一");wait("gameDetectionIconState","来自当前游戏 EXE")
        assert page.locator("#gameDetectionIcon").is_visible()
        assert page.locator("#gameDetectionIcon").evaluate("i=>i.complete&&i.naturalWidth>0")
        wait("gameDetectionAudio","尚未看到");wait("gameDetectionActive","没有运行");wait("gameDetectionSelected","尚未选中")
        evidence=os.environ.get("BT_GAME_TEST_EVIDENCE")
        if evidence:page.locator("#game-detection").screenshot(path=str(Path(evidence)/"unique-game.png"))
        for width in [390,1024,1440]:
            page.set_viewport_size({"width":width,"height":844});assert page.evaluate("document.documentElement.scrollWidth<=innerWidth")
            assert page.locator('[data-nav][data-route="game-detection"]:visible').count()>=1
        page.locator('[data-nav][data-route="workspace"]:visible').first.click()
        page.locator('[data-nav][data-route="game-detection"]:visible').first.click();wait("gameDetectionStatus","唯一")
        world["audio"]=[row];refresh();wait("gameDetectionAudio","有 Windows 音频会话")
        world["matches"]=[row,{**row,"id":"11:21","pid":11}];refresh();wait("gameDetectionStatus","识别冲突");assert page.locator("#gameDetectionIcon").is_hidden()
        if evidence:page.locator("#game-detection").screenshot(path=str(Path(evidence)/"ambiguous-games.png"))
        world["matches"]=[];refresh();wait("gameDetectionStatus","未发现");assert page.locator("#gameDetectionIcon").is_hidden()
        world["matches"]=[{**row,"id":"10:21"}];world["icon"]=None;refresh();wait("gameDetectionIconState","没有可用");wait("gameDetectionAudio","尚未看到")
        world["complete"]=False;refresh();wait("gameDetectionStatus","快照不完整");assert page.locator("#gameDetectionMatches li").count()==0
        assert not writes and not errors and not unhandled,(writes,errors,unhandled)
        browser.close()
    print("PASS: real browser navigation/mobile, unique/silent, genuine ICO decode, audio available, ambiguity, exit, reused PID, missing icon, incomplete snapshot, no writes/network/device")
if __name__=="__main__":run()
