# SPDX-License-Identifier: GPL-3.0-only
"""Compare a rebuilt Windows DLL with a signed copy excluding PE signing metadata."""
import argparse
import hashlib
import struct
from pathlib import Path

EXPECTED = "93d039d85e66d3944e0b22a2b29fc82dbda6599191be3e36b59949c78d925177"


def normalize(data: bytes) -> bytes:
    if data[:2] != b"MZ":
        raise ValueError("not a PE file")
    pe = struct.unpack_from("<I", data, 0x3c)[0]
    if data[pe : pe + 4] != b"PE\x00\x00":
        raise ValueError("invalid PE header")
    optional = pe + 24
    if struct.unpack_from("<H", data, optional)[0] != 0x20B:
        raise ValueError("expected PE32+")
    offsets = optional + 112 + 8 * 4
    certificate, length = struct.unpack_from("<II", data, offsets)
    if certificate or length:
        if certificate < offsets + 8 or not length or certificate + length != len(data):
            raise ValueError("unexpected PE signing overlay")
        data = data[:certificate]
    checksum = optional + 64
    return data[:checksum] + bytes(4) + data[checksum + 4 : offsets] + bytes(8) + data[offsets + 8 :]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("original", type=Path)
    parser.add_argument("rebuilt", type=Path)
    args = parser.parse_args()
    original = normalize(args.original.read_bytes())
    rebuilt = normalize(args.rebuilt.read_bytes())
    for name, body in (("original", original), ("rebuilt", rebuilt)):
        print(f"{name}: {hashlib.sha256(body).hexdigest()}")
    if original != rebuilt or hashlib.sha256(rebuilt).hexdigest() != EXPECTED:
        return 1
    print("PASS: identical PE content excluding signing metadata")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
