# SPDX-License-Identifier: GPL-3.0-only
"""No ACL/zone changes. Verify actual path, startup and optional production-negotiation refusals."""
import argparse
import ctypes
from ctypes import wintypes
import hashlib
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request


def integrity(path):
    """Read mandatory labels through the Win32 API, independent of icacls language."""
    if os.name != "nt":
        raise OSError("Windows integrity verification requires Windows")
    adv = ctypes.WinDLL("advapi32", use_last_error=True)
    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    p = ctypes.c_void_p
    label = 0x10  # LABEL_SECURITY_INFORMATION: not the audit SACL
    adv.GetNamedSecurityInfoW.argtypes = [wintypes.LPWSTR, wintypes.DWORD, wintypes.DWORD,
                                          p, p, p, p, ctypes.POINTER(p)]
    adv.GetNamedSecurityInfoW.restype = wintypes.DWORD
    adv.ConvertSecurityDescriptorToStringSecurityDescriptorW.argtypes = [
        p, wintypes.DWORD, wintypes.DWORD, ctypes.POINTER(p), p]
    adv.ConvertSecurityDescriptorToStringSecurityDescriptorW.restype = wintypes.BOOL
    k32.LocalFree.argtypes = [p]
    k32.LocalFree.restype = p
    sd, raw = p(), p()
    err = adv.GetNamedSecurityInfoW(str(path), 1, label, None, None, None, None, ctypes.byref(sd))
    if err:
        raise ctypes.WinError(err)
    try:
        if not adv.ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, 1, label, ctypes.byref(raw), None):
            raise ctypes.WinError(ctypes.get_last_error())
        sddl = ctypes.wstring_at(raw.value)
        labels = re.findall(r"\(ML;([^;]*);[^;]*;[^;]*;[^;]*;([^;)]+)\)", sddl)
        if sddl.count("(ML;") != len(labels):
            raise ValueError(f"unrecognised mandatory label: {path}")
        values = {"UN": 0, "LW": 4096, "ME": 8192, "MP": 8448, "HI": 12288, "SI": 16384}
        ids = []
        for flags, sid in labels:
            if "IO" in flags:  # inherit-only ACE, not the current file
                continue
            if sid in values:
                ids.append(values[sid])
            elif re.fullmatch(r"S-1-16-\d+", sid):
                ids.append(int(sid.rsplit("-", 1)[1]))
            else:
                raise ValueError(f"unknown mandatory integrity SID {sid}: {path}")
        return min(ids, default=8192)  # Unlabelled file objects are treated as medium.
    finally:
        if raw:
            k32.LocalFree(raw)
        k32.LocalFree(sd)


def check_label(path):
    level = integrity(path)
    if level < 8192:
        raise ValueError(f"Low mandatory integrity ({level}): {path}. Same bytes at this path may fail "
                         "ordinary data startup (os error 5). No label or permissions were changed.")
    print(f"PASS actual path integrity {level}: {path}")


def require_idle():
    # Match the launcher's session-local singleton. Open (don't create, acquire
    # or signal) it. Access-denied or unreadable state must not authorize a start.
    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    k32.OpenMutexW.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.LPCWSTR]
    k32.OpenMutexW.restype = wintypes.HANDLE
    k32.CloseHandle.argtypes = [wintypes.HANDLE]
    k32.CloseHandle.restype = wintypes.BOOL
    handle = k32.OpenMutexW(0x100000, False, r"Local\BTHaptics.Web.Instance")
    if handle:
        k32.CloseHandle(handle)
        raise RuntimeError("Existing BT-Haptics is running. Close it before startup verification; "
                           "the active instance was not contacted or stopped.")
    err = ctypes.get_last_error()
    if err != 2:  # ERROR_FILE_NOT_FOUND is the sole affirmative idle result
        raise ctypes.WinError(err)


def verify_production_routes(opener, base, token):
    # Deliberately no device/source/authorization or motor commands.
    # Ordinary player must expose no validation route, and even the
    # separate lab rejects these empty payloads before a hardware identity scan.
    headers = {"X-BT-Haptics-Token": token, "X-BT-Haptics-Request": "1",
               "Content-Type": "application/json"}
    def state():
        with opener.open(urllib.request.Request(base + "/api/session", headers=headers), timeout=2) as res:
            return json.load(res).get("state")
    if state() != "stopped":
        raise RuntimeError("isolated production session is unexpectedly active")
    for phase in ("prepare", "start", "cancel"):
        req = urllib.request.Request(base + "/api/session/receiver-validation/" + phase,
                                     data=b"{}", headers=headers, method="POST")
        try:
            with opener.open(req, timeout=2) as res:
                status = res.status
        except urllib.error.HTTPError as err:
            status = err.code
            err.close()
        if status != 404:
            raise RuntimeError(f"ordinary player exposes wireless validation {phase}: HTTP {status}")
        print(f"PASS ordinary player refuses wireless {phase} (404, no selected target or grant)")
    if state() != "stopped":
        raise RuntimeError("invalid validation routes changed the isolated session")
    print("PASS isolated session stayed stopped")


def smoke(exe, production_routes=False, inspection=None):
    require_idle()
    # Distinct ordinary user Temp profile, not a Low staging directory or player data.
    with tempfile.TemporaryDirectory(prefix="bth-ordinary-start-") as tmp:
        data = Path(tmp)
        check_label(data)
        options = data / "app-options.json"
        options.write_text(json.dumps({"keepAwake": False, "startAtLogin": False}), encoding="utf8")
        check_label(options)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        env = {**os.environ, "BT_HAPTICS_DATA_DIR": str(data)}
        with tempfile.TemporaryFile() as log:
            proc = subprocess.Popen([str(exe), "--no-browser", "--port", str(port)], env=env,
                                    stdout=log, stderr=subprocess.STDOUT, creationflags=subprocess.CREATE_NO_WINDOW)
            try:
                deadline = time.monotonic() + 15
                # Never use a configured HTTP proxy for local startup.
                opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
                base = f"http://127.0.0.1:{port}"
                while time.monotonic() < deadline and proc.poll() is None:
                    try:
                        with opener.open(base + "/release/", timeout=1) as response:
                            body = response.read(1024 * 1024)
                            ready = (response.status == 200 and b"<title>BT-Haptics" in body
                                     and (data / "api-token.txt").is_file() and proc.poll() is None)
                        if ready and (production_routes or inspection):
                            verified = (data / "api-token.txt").read_text("utf8").strip()
                    except (OSError, urllib.error.URLError):
                        time.sleep(0.12)
                        continue
                    if not ready:
                        time.sleep(0.12)
                        continue
                    print("PASS isolated ordinary user-data startup: GET /release/ 200; no device APIs")
                    # The startup retry budget is only for startup. A later
                    # browser/HTTP inspection raising TimeoutError (an OSError)
                    # must surface its real failure, never become "launch
                    # failed" or retry a partly completed inspection.
                    if production_routes:
                        verify_production_routes(opener, base, verified)
                    if inspection:
                        inspection(opener, base, verified)
                    return
                log.seek(0)
                # Do not spill URLs/tokens/configuration into the console.
                error5 = "os error 5" in log.read().decode("utf-8", errors="replace")
                raise RuntimeError(f"ordinary profile launch failed: exit={proc.poll()} os_error_5={error5}")
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    try:
                        proc.wait(timeout=4)
                    except subprocess.TimeoutExpired:
                        proc.kill()
                        proc.wait(timeout=4)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file", type=Path)
    parser.add_argument("--same-as", type=Path)
    parser.add_argument("--startup", action="store_true")
    parser.add_argument("--production-routes", action="store_true",
                        help="Also require the three empty validation requests to be absent on the ordinary player")
    args = parser.parse_args()
    exe = args.file.resolve(strict=True)
    check_label(exe)
    if args.same_as and hashlib.sha256(exe.read_bytes()).digest() != hashlib.sha256(args.same_as.read_bytes()).digest():
        raise ValueError("root and audited candidate bytes differ")
    if args.startup:
        if not exe.is_file() or exe.name.lower() != "bt-haptics.exe":
            raise ValueError("only the selected BT-Haptics.exe may be started")
        smoke(exe, args.production_routes)
    elif args.production_routes:
        parser.error("--production-routes needs --startup")


if __name__ == "__main__":
    main()
