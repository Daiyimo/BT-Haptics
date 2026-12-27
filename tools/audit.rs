// SPDX-License-Identifier: GPL-3.0-only
//! Inspect the shipped image directly. Payloads are embedded as uncompressed byte
//! slices by the Rust compiler. Require byte-for-byte identity and native x64 PE.
use std::{env, fs, path::PathBuf};
fn pe(image: &[u8]) -> bool {
    let Some(bytes) = image.get(60..64) else {
        return false;
    };
    let p = u32::from_le_bytes(bytes.try_into().unwrap()) as usize;
    image.starts_with(b"MZ")&&image.get(p..p+6)==Some(b"PE\0\0\x64\x86")&&image.get(p+24..p+26)==Some(&[11,2])&&
 // Data directory 14 is the CLR header, after the 112-byte PE32+ optional header.
 image.get(p+248..p+256)==Some(&[0;8])
}
fn occurrences(blob: &[u8], needle: &[u8]) -> usize {
    blob.windows(2)
        .enumerate()
        .filter(|(at, b)| *b == &needle[..2] && blob[*at..].starts_with(needle))
        .count()
}
fn main() {
    let files: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    assert!(
        matches!(files.len(), 2 | 4),
        "expected audio or full payload list"
    );
    let blob = fs::read(&files[0]).unwrap();
    assert!(pe(&blob), "not a native Windows x64 player");
    let names = [
        "bt-haptics-engine.exe",
        "KunpengBridge.Preview.exe",
        "libVIIPER.dll",
    ];
    for (file, name) in files[1..].iter().zip(names) {
        assert_eq!(file.file_name().unwrap(), name);
        let bytes = fs::read(file).unwrap();
        assert!(pe(&bytes), "invalid native module {name}");
        assert_eq!(
            occurrences(&blob, &bytes),
            1,
            "missing, changed or repeated {name}"
        );
    }
    let embedded = blob
        .windows(2)
        .enumerate()
        .skip(1)
        .filter(|(i, b)| *b == b"MZ" && pe(&blob[*i..]))
        .count();
    assert_eq!(embedded, files.len() - 1, "unexpected embedded executable");
    for forbidden in [
        "coreclr.dll",
        "hostfxr.dll",
        "BT-Haptics.Core.dll",
        "KP70HapticsEngine.exe",
        "HidHideSetup.exe",
        "usbipsetup.exe",
        "onnxruntime.dll",
        "silero_vad.onnx",
    ] {
        assert_eq!(
            occurrences(&blob, forbidden.as_bytes()),
            0,
            "unexpected {forbidden}"
        );
    }
    // Resolve each source next to this checker at compile time. The release
    // audit may run in a staging directory outside the checkout.
    macro_rules! require_asset {
        ($path:literal) => {
            assert!(
                occurrences(
                    &blob,
                    include_bytes!(concat!("../src/BT-Haptics.Web/", $path))
                ) >= 1,
                "missing {}",
                $path
            );
        };
    }
    require_asset!("tray.ico");
    require_asset!("wwwroot/index.html");
    require_asset!("wwwroot/ds5.png");
    require_asset!("wwwroot/kunpeng706d.png");
    println!("PASS: native x64 launcher, embedded modules and UI resources verified");
}
