# SPDX-License-Identifier: GPL-3.0-only
"""Driver-free USB/IP client for the actual Windows release engine and ASB14 DLL."""
from pathlib import Path
import socket
import struct
import subprocess
import sys
import threading
import time

HOST = "127.0.0.1"
USBIP = 0x0111
DS5 = (0x054C, 0x0CE6)
REPORT = bytes([45, 46, 47, 48]) + bytes(28) + b"\xc0"


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


def read(stream, length):
    data = stream.read(length)
    check(len(data) == length, "Unexpected EOF")
    return data


def listeners(pid):
    # Both address families. Avoid depending on the localized LISTENING label.
    rows = subprocess.check_output(["netstat.exe", "-ano"], timeout=5).splitlines()
    return [fields[1].decode("ascii") for row in rows if len(fields := row.split()) == 5
            and fields[0] == b"TCP" and fields[-1] == str(pid).encode()
            and fields[2] in (b"0.0.0.0:0", b"[::]:0")]


def request(port, child=None, bus_id=None):
    op = 5 if bus_id is None else 3  # OP_REQ_DEVLIST / OP_REQ_IMPORT
    sock = socket.create_connection((HOST, port), timeout=3)
    with sock:
        sock.sendall(struct.pack("!HHI", USBIP, 0x8000 | op, 0) + (bus_id or b""))
        with sock.makefile("rb") as stream:
            check(struct.unpack("!HHI", read(stream, 8)) == (USBIP, op, 0), "USB/IP request failed")
            if op == 5:
                check(struct.unpack("!I", read(stream, 4)) == (1,), "Expected one USB device")
            device = read(stream, 312)
            bus, number, _, vid, pid = struct.unpack_from("!IIIHH", device, 288)
            check((vid, pid) == DS5, "Expected DualSense VID/PID")
            if op == 5:
                read(stream, device[-1] * 4)  # interface records
                return device[256:288]
            check(bus_id == device[256:288], "Imported a different bus ID")
            test_device(sock, stream, (bus << 16) | number, child)


def asb_input(keys, lt=0, rt=0, lx=128, ly=128, rx=128, ry=128, dpad=0, touch_x=0, touch_y=0, touch=False):
    """33-byte ASB input state: axes centered at 128, keys in frame[7:9]."""
    frame = bytearray(33)
    frame[0], frame[1], frame[2], frame[3] = lx, ly, rx, ry
    frame[4], frame[5], frame[6] = lt, rt, dpad
    frame[7:9] = struct.pack("<H", keys)
    if touch:
        frame[9:11] = struct.pack("<H", touch_x)
        frame[11:13] = struct.pack("<H", touch_y)
        frame[13] = 1
    frame[32] = 0xC0
    return bytes(frame)


def virtual_buttons(report):
    """Decode the virtual DualSense USB input report (b[8..11]) and touch state."""
    check(report[0] == 0x01 and len(report) == 64, "Bad virtual DS input report")
    low, mid, high = report[8], report[9], report[10]
    buttons = (low & 0xF0) | (mid << 8) | (high << 16)
    return buttons, (report[33] & 0x80) == 0


def send_input(child, frame):
    child.stdin.write(frame)
    child.stdin.flush()
    feedback = []
    for _ in range(33):
        length = read(child.stdout, 1)[0]
        if length == 0:
            return feedback
        check(3 <= length <= 128, "Invalid feedback length")
        feedback.append(read(child.stdout, length))
    raise RuntimeError("Missing engine acknowledgement")


def test_device(sock, stream, device, child):
    def submit(seq, endpoint, direction, size, setup=b"", payload=b""):
        sock.sendall(struct.pack("!10I8s", 1, seq, device, direction, endpoint,
                                 0, size, 0, 0, 0, setup) + payload)
        reply = struct.unpack("!10I8s", read(stream, 48))
        check(reply[:2] == (3, seq) and reply[5:7] == (0, size), "USB URB failed")
        if direction:
            return read(stream, size)

    descriptor = submit(1, 0, 1, 18, bytes.fromhex("80 06 00 01 00 00 12 00"))
    check(struct.unpack_from("<HH", descriptor, 8) == DS5, "Bad USB device descriptor")
    submit(2, 0, 0, 0, bytes.fromhex("00 09 01 00 00 00 00 00"))
    exchange(child)
    check(submit(3, 4, 1, 64)[:5] == b"\x01" + REPORT[:4], "Wrong HID axes")
    # Set both trigger validity bits as well as the ordinary rumble bit.
    hid = bytearray(48)
    hid[:5] = bytes([2, 13, 0, 33, 44])
    hid[11:16] = bytes([0x27, 0x84, 0, 61, 40])  # right machine
    hid[22:26] = bytes([0x21, 3, 0, 56])        # left ramp
    submit(4, 3, 0, 48, payload=hid)

    rumble = triggers = False
    for _ in range(30):
        for packet in exchange(child):
            if packet.startswith(bytes([1, 30, 0, 1, 0, 33, 44])):
                rumble = True
            if packet.startswith(bytes([1, 30, 0, 12])):
                check(packet[8:19] == hid[11:22] and packet[19:30] == hid[22:33], "Trigger blocks swapped or lost")
                triggers = True
        if rumble and triggers:
            break
        time.sleep(.002)
    if not (rumble and triggers):
        raise RuntimeError("Missing HID rumble or trigger feedback")

    # B: virtual key mapping through the locked ASB14 adapter.
    options, create, touchpad = 0x2000, 0x1000, 0x20000
    cross, circle, square, triangle = 0x20, 0x40, 0x10, 0x80
    r3 = 0x8000
    vectors = [
        ("Start/Options", 0x2000, options, False, False),
        ("Back/Create", 0x1000, create, False, False),
        ("A/Cross", 0x0020, cross, False, False),
        ("B/Circle", 0x0040, circle, False, False),
        ("X/Square", 0x0010, square, False, False),
        ("Y/Triangle", 0x0080, triangle, False, False),
        ("Back+R3 touch click", 0x0002, touchpad, True, True),
        ("Back+R3 touch off", 0x9000, create | r3, False, False),
        ("Start+Back+R3 touch click", 0x2002, options | touchpad, True, True),
        ("Faces+Start", 0x20F0, cross | circle | square | triangle | options, False, False),
        ("Released", 0x0000, 0, False, False),
    ]
    for name, keys, expected, touch, click in vectors:
        send_input(child, asb_input(keys, touch_x=960, touch_y=540, touch=touch))
        buttons, active = virtual_buttons(submit(5, 4, 1, 64))
        check(buttons == expected, f"{name}: virtual buttons {buttons:#x}, expected {expected:#x}")
        check(active == click, f"{name}: touch contact {active}, expected {click}")
    # Input is independent of heavy trigger/rumble feedback traffic.
    for _ in range(5):
        send_input(child, asb_input(0x20F0))
        buttons, _ = virtual_buttons(submit(6, 4, 1, 64))
        check(buttons == 0x20F0, "Virtual buttons lost under feedback traffic")

    # D: lightbar read-only decode. Valid RGB, black, invalid bits, and release.
    def lightbar_output(flags2, rgb, trigger_flags=0):
        out = bytearray(48)
        out[0] = 0x02
        out[1] = trigger_flags
        out[2] = flags2
        out[45:48] = bytes(rgb)
        submit(7, 3, 0, 48, payload=out)
        return exchange(child)

    def light_frames(packets):
        return [p for p in packets if len(p) == 33 and p[:4] == bytes([1, 30, 0, 0]) and p[4] & 0x0C]

    frames = light_frames(lightbar_output(0x04, (12, 34, 56)))
    check(len(frames) == 1 and frames[0][4] == 0x04 and frames[0][30:33] == bytes([12, 34, 56]),
          f"Valid lightbar RGB not delivered: {frames!r}")
    frames = light_frames(lightbar_output(0x04, (0, 0, 0)))
    check(len(frames) == 1 and frames[0][30:33] == b"\0\0\0", "Valid black lightbar lost")
    frames = light_frames(lightbar_output(0x01, (255, 255, 255)))
    check(not frames, "Invalid lightbar flags must not overwrite or emit a color")
    frames = light_frames(lightbar_output(0x08, (0, 0, 0)))
    check(len(frames) == 1 and frames[0][4] == 0x08, "Lightbar release not delivered")

    # C06: input round trip without and with queued feedback traffic.
    def latency_benchmark(loaded):
        latencies, lost = [], 0
        for i in range(120):
            keys = [0x20, 0x40, 0x10, 0x80, 0x20F0, 0x2000, 0x00, 0x1000][i % 8]
            if loaded:
                # Mix changing lightbar requests with both triggers and grip rumble.
                combined = bytearray(hid)
                combined[2] |= 0x04
                combined[45:48] = bytes([i, 255 - i, 40])
                for _ in range(3):
                    submit(8, 3, 0, 48, payload=combined)
            started = time.perf_counter()
            send_input(child, asb_input(keys))
            buttons, _ = virtual_buttons(submit(9, 4, 1, 64))
            latencies.append((time.perf_counter() - started) * 1000)
            if buttons != keys:
                lost += 1
        latencies.sort()
        at = lambda p: latencies[min(len(latencies) - 1, int(len(latencies) * p))]
        return at(0.5), at(0.95), at(0.99), latencies[-1], lost

    baseline = latency_benchmark(False)
    loaded = latency_benchmark(True)
    check(loaded[4] == 0, f"lost keys under feedback load: {loaded[4]}")
    check(baseline[4] == 0, f"lost keys without load: {baseline[4]}")
    for name, values in (("baseline", baseline), ("loaded", loaded)):
        print(f"INPUT_BENCH {name} p50={values[0]:.2f}ms p95={values[1]:.2f}ms "
              f"p99={values[2]:.2f}ms max={values[3]:.2f}ms lost={values[4]}")


def exchange(child):
    child.stdin.write(REPORT)
    child.stdin.flush()
    feedback = []
    for _ in range(33):
        length = read(child.stdout, 1)[0]
        if length == 0:
            return feedback
        check(3 <= length <= 128, "Invalid feedback length")
        feedback.append(read(child.stdout, length))
    raise RuntimeError("Missing engine acknowledgement")


def verify(engine, library):
    with subprocess.Popen([engine, "--ds-usb-v1", library, "--loopback"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
        watchdog = threading.Timer(20, child.kill)
        watchdog.start()
        try:
            check(read(child.stdout, 1) == b"\0", "USB engine startup failed")
            addresses = listeners(child.pid)
            check(len(addresses) == 1 and addresses[0].rsplit(":", 1)[0] == HOST,
                  f"Unexpected listening addresses {addresses}")
            port = int(addresses[0].split(":")[-1])
            bus_id = request(port)
            request(port, child, bus_id)
            child.stdin.close()
            check(child.wait(5) == 0 and not listeners(child.pid), "USB cleanup failed")
        finally:
            watchdog.cancel()
            if child.poll() is None:
                child.kill()
    print("PASS: IPv4 loopback only, USB/IP list/import, USB descriptor, HID input/feedback, LT/RT mapping, shutdown")


if __name__ == "__main__":
    verify(*(Path(arg).resolve(strict=True) for arg in sys.argv[1:]))
