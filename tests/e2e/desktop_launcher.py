# SPDX-License-Identifier: GPL-3.0-only
"""Interactive Windows check for the installed, single-file 706D launcher."""
import argparse
import ctypes as ct
from ctypes import wintypes as win
from pathlib import Path
import os
import socket
import subprocess
import tempfile
import time
import urllib.request


class TrayId(ct.Structure):
    _fields_ = [('size', win.DWORD), ('window', win.HWND), ('id', win.UINT), ('guid', ct.c_byte * 16)]


def registered(pid):
    found = None

    @ct.WINFUNCTYPE(win.BOOL, win.HWND, win.LPARAM)
    def check(window, _):
        nonlocal found
        owner = win.DWORD()
        ct.windll.user32.GetWindowThreadProcessId(win.HWND(window), ct.byref(owner))
        if owner.value == pid:
            key = TrayId(ct.sizeof(TrayId), window, 1)
            if ct.windll.shell32.Shell_NotifyIconGetRect(ct.byref(key), ct.byref(win.RECT())) >= 0:
                found = window
        return not found

    ct.windll.user32.EnumWindows(check, 0)
    return found


def activation_state(proc, log):
    output = Path(log.name).read_bytes()
    return (f'exit={proc.poll()}, tray={registered(proc.pid)}, '
            f'browser_reached={b"Desktop browser reached" in output}, '
            f'tray_registration_failed={"Windows 未能添加托盘图标".encode() in output}')


def check_desktop(exe, startup):
    if not ct.windll.shell32.ExtractIconExW(str(exe), -1, None, None, 0):
        raise RuntimeError('EXE has no icon')
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        port = listener.getsockname()[1]
    with tempfile.TemporaryDirectory() as temp, open(Path(temp, "startup.log"), "wb") as log:
        env = dict(os.environ, BT_HAPTICS_DATA_DIR=temp)
        # Never request the HTML ourselves. Only a real browser visit should satisfy the launcher.
        command = [str(exe), '--port', str(port)]
        proc = subprocess.Popen(command + (['--startup'] if startup else []), env=env, stderr=log)
        try:
            if startup:
                deadline = time.monotonic() + 15
                while proc.poll() is None and not registered(proc.pid) and time.monotonic() < deadline:
                    time.sleep(0.2)
                if not registered(proc.pid):
                    raise RuntimeError('No tray on login. ' + activation_state(proc, log))
                subprocess.run(command, env=env, check=True, timeout=10)
            deadline = time.monotonic() + 25
            while proc.poll() is None and time.monotonic() < deadline:
                if registered(proc.pid) and b'Desktop browser reached' in Path(log.name).read_bytes():
                    client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
                    with client.open(f'http://127.0.0.1:{port}/app-icon.ico', timeout=3) as icon:
                        if icon.read() != (Path(__file__).resolve().parents[2] / 'src/BT-Haptics.Web/tray.ico').read_bytes():
                            raise RuntimeError('Web icon differs from tray.ico')
                    if not list(Path(temp, 'ds-bridge').glob('*/KunpengBridge.Preview.exe')):
                        raise RuntimeError('Expected the bundled DualSense launcher, got the audio-only build')
                    route = 'Edge retry' if b'Trying Edge once' in Path(log.name).read_bytes() else 'default browser'
                    window = registered(proc.pid)
                    if not window or not ct.windll.user32.PostMessageW(win.HWND(window), 0x0010, 0, 0):
                        raise RuntimeError("Could not request tray shutdown")
                    if proc.wait(timeout=8) != 0 or (Path(temp) / "api-token.txt").exists() or registered(proc.pid):
                        raise RuntimeError("Tray shutdown or token cleanup failed")
                    print(f'PASS: cold start, Explorer tray, {route}, icon, DualSense bridge')
                    return
                time.sleep(0.2)
            raise RuntimeError('Launcher did not pass desktop checks. ' + activation_state(proc, log))
        finally:
            if proc.poll() is None:
                proc.terminate()
            proc.wait(timeout=5)


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('exe', type=Path, nargs='?', default=Path('BT-Haptics.exe'))
    cli.add_argument('--startup', action='store_true', help='Launch on login, then activate from a second instance')
    args = cli.parse_args()
    check_desktop(args.exe.resolve(strict=True), args.startup)
