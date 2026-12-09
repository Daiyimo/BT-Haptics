"""Read a .NET single-file v6 bundle and report SHA-256 hashes for its contents."""

import argparse
import hashlib
import io
import json
import struct
import zlib
from pathlib import Path, PurePosixPath, PureWindowsPath


BUNDLE_MARKER = bytes.fromhex(
    "8b1202b96a612038727b930214d7a03213f5b9e6efae3318ee3b2dce24b36aae"
)


def read_string(stream):
    length = 0
    for shift in range(0, 35, 7):
        (part,) = struct.unpack("B", stream.read(1))
        length |= (part & 0x7F) << shift
        if part < 128:
            value = stream.read(length)
            if len(value) != length:
                raise ValueError("Truncated string in the bundle manifest")
            return value.decode("utf-8")
    raise ValueError("Invalid string length in the bundle manifest")


def read_manifest(reference, output_dir=None):
    data = reference.read_bytes()
    marker = data.find(BUNDLE_MARKER)
    if data[:2] != b"MZ" or marker < 8:
        raise ValueError("Expected the Windows apphost and single-file bundle marker")
    (header_offset,) = struct.unpack_from("<q", data, marker - 8)
    if not marker < header_offset <= len(data) - 12:
        raise ValueError("Invalid bundle header offset")

    stream = io.BytesIO(data)
    stream.seek(header_offset)
    major, minor, count = struct.unpack("<III", stream.read(12))
    if major != 6 or count > (len(data) - header_offset) // 26:
        raise ValueError("Unsupported bundle manifest version or entry count")
    bundle_id = read_string(stream)
    stream.seek(40, io.SEEK_CUR)
    output_dir = output_dir.resolve() if output_dir else None
    entries = []
    seen_paths = set()

    for _ in range(count):
        offset, size, packed_size, kind = struct.unpack("<qqqB", stream.read(25))
        name = read_string(stream)
        relative = PurePosixPath(name)
        windows = PureWindowsPath(name)
        if (
            not relative.parts or relative.is_absolute() or ".." in relative.parts
            or windows.drive or "\\" in name or ":" in name
            or name.casefold() in seen_paths
        ):
            raise ValueError(f"Invalid or duplicate embedded path {name!r}")
        seen_paths.add(name.casefold())
        stored_size = packed_size or size
        if min(offset, size, packed_size) < 0 or offset + stored_size > header_offset:
            raise ValueError(f"Invalid embedded range for {name}")
        payload = data[offset:offset + stored_size]
        if packed_size:
            payload = zlib.decompress(payload, wbits=-zlib.MAX_WBITS)
        if len(payload) != size:
            raise ValueError(f"Decompressed size differs from the manifest for {name}")
        if output_dir:
            target = output_dir.joinpath(*relative.parts).resolve()
            if not target.is_relative_to(output_dir):
                raise ValueError(f"Embedded path escapes the output directory: {name}")
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as output:
                output.write(payload)
        entries.append(
            {
                "path": name,
                "type": kind,
                "size": size,
                "packed": packed_size,
                "offset": offset,
                "sha256": hashlib.sha256(payload).hexdigest(),
            }
        )

    return {
        "file": reference.name,
        "sha256": hashlib.sha256(data).hexdigest(),
        "format": f"{major}.{minor}",
        "id": bundle_id,
        "entries": entries,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("--extract", type=Path, help="write bundle entries to this directory")
    parser.add_argument("--manifest", type=Path, help="write JSON to this file instead of stdout")
    args = parser.parse_args()
    manifest = json.dumps(read_manifest(args.reference, args.extract), indent=2) + "\n"
    if args.manifest:
        args.manifest.parent.mkdir(parents=True, exist_ok=True)
        args.manifest.write_text(manifest, encoding="utf-8")
    else:
        print(manifest, end="")


if __name__ == "__main__":
    main()
