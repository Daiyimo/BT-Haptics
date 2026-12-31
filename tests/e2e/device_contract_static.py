"""Physical-device view contract on synthetic inputs: never launch the app or touch HID."""
import argparse
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
import json
from pathlib import Path
import tempfile
from threading import Thread
from urllib.parse import urlsplit

import webui_e2e as ui

WEB = ui.ROOT / "src/BT-Haptics.Web/wwwroot"
PHOTO = "923464e07dabe43a2feb8b2606337b5a5968b4562b69f3a2730066e6fcf4f320"


def run(photo=None):
    errors = []
    late_status = []
    class Assets(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def reject_mutation(self):
            errors.append(f'unmocked mutation: {self.command} {urlsplit(self.path).path}')
            self.send_error(405)

        do_POST = do_PUT = do_DELETE = do_PATCH = reject_mutation

        def do_GET(self):
            path = urlsplit(self.path).path
            name = path.lstrip("/")
            if path == "/api/status":
                # A page-level route may be removed while its last poll is in
                # flight during page.close. Explicitly serve *only* immutable
                # empty status outside that route, never launch an app. Any
                # other unexpected API or write still fails this suite.
                late_status.append(path)
                data = json.dumps({"session":{"state":"stopped","running":False},
                                   "activeDevice":None,"inputRates":[],"drivers":{}}).encode()
                mime = "application/json"
            elif path == "/release/":
                classes = "public-release bridge-native" + (" local-apex5-art" if photo else "")
                html = (WEB / "index.html").read_text("utf8")
                data = html.replace('<html lang="zh-CN">', f'<html lang="zh-CN" class="{classes}">').encode()
                mime = "text/html; charset=utf-8"
            elif path == "/apex5-local.png" and photo:
                data, mime = photo, "image/png"
            elif path in ("/app-icon.ico", "/favicon.ico", "/favicon.svg"):
                data, mime = (WEB.parent / "tray.ico").read_bytes(), "image/x-icon"
            else:
                name = {"ps5.png": "ds5.png", "game-levels.js": "public-game-levels.js"}.get(name, name)
                mime = {".js": "text/javascript", ".css": "text/css", ".png": "image/png"}.get(Path(name).suffix)
                if not mime or Path(name).name != name or not (WEB / name).is_file():
                    errors.append(f"unexpected asset or unmocked API: {path}")
                    return self.send_error(404)
                data = (WEB / name).read_bytes()
            self.send_response(200)
            self.send_header("Content-Type", mime)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Content-Security-Policy", "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; font-src 'self'; frame-ancestors 'none'; base-uri 'none'")
            self.end_headers()
            self.wfile.write(data)

    def check(name, ok, detail=""):
        if not ok:
            raise AssertionError(f"{name}: {detail}")
        checks.add(name)

    with ThreadingHTTPServer(("127.0.0.1", 0), Assets) as srv:
        Thread(target=srv.serve_forever, daemon=True).start()
        try:
            with ui.sync_playwright() as pw, tempfile.TemporaryDirectory(prefix="bt-art-fixture-") as tmp:
                browser = pw.chromium.launch(headless=True, executable_path=os.environ.get("BT_CHROME"),
                                             args=["--disable-gamepad-platform", "--disable-background-networking"])
                for group, receiver in [("IG_02", False), ("IG_00", True)]:
                    checks = set()
                    ui.check_apex5_mapped_ui(browser, f"http://127.0.0.1:{srv.server_port}", "offline-fixture",
                                             check, errors, Path(tmp), bool(photo), group, receiver)
                    required = {"Ambiguous shared PID explicitly diagnosed at home/sidebar/test with no src or overlay",
                                "APEX5 reconnect restores the shared APEX5 artwork",
                                "APEX5 mapped Y up/down stays distinct on both actual SVG stick markers",
                                "APEX5 mapped fixture never enables browser rumble",
                                "Provider group list remains height bounded and scrollable under release CSP",
                                ("APEX5 homepage, sidebar and native test share one decoded asset" if photo else
                                 "No approved OEM photo: all three views have no image source and show a diagnostic")}
                    if required - checks or errors:
                        raise AssertionError((required - checks, errors[:8]))
                    print(f"PASS {group}: {len(checks)} physical-view checks; OEM={bool(photo)}; no launcher/device")
                browser.close()
                if errors:
                    raise AssertionError(errors[:8])
                print(f"PASS static server denied all unmocked mutations; immutable extra status GETs={len(late_status)}")
        finally:
            srv.shutdown()


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--local-photo", type=Path, help="Optional explicit approved local image; never bundled")
    args = cli.parse_args()
    run()
    if args.local_photo:
        photo = args.local_photo.read_bytes()
        if len(photo) != 146667 or sha256(photo).hexdigest() != PHOTO:
            raise ValueError("incorrect local test fixture; only the exact authorized image is accepted")
        run(photo)
