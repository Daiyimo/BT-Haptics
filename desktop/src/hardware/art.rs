// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use super::{catalog, system};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::sync::LazyLock;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Face {
    key: &'static str,
    lx: i32,
    ly: i32,
    rx: i32,
    ry: i32,
    dx: i32,
    dy: i32,
    fx: i32,
    fy: i32,
    step: i32,
    view_x: i32,
    menu_x: i32,
    nav_y: i32,
    home_x: i32,
    home_y: i32,
}

pub(super) fn face(pid: &str) -> Option<Face> {
    let key = catalog::model(pid)?.key;
    // Calibrated centers in the 460 x 342 diagram. The 706D uses a
    // separate bundled image and the original 738 x 552 coordinates.
    let [
        lx,
        ly,
        rx,
        ry,
        dx,
        dy,
        fx,
        fy,
        step,
        view_x,
        menu_x,
        nav_y,
        home_x,
        home_y,
    ] = match key {
        "kp20" => [
            131, 125, 280, 182, 179, 183, 329, 125, 26, 184, 276, 103, 246, 129,
        ],
        "kp20jcb" => [
            124, 120, 284, 183, 177, 183, 336, 121, 28, 182, 278, 98, 249, 126,
        ],
        "kp20zhs" => [
            129, 118, 282, 181, 179, 179, 331, 120, 26, 185, 276, 98, 246, 125,
        ],
        "kp20eb" => [
            130, 124, 280, 183, 183, 185, 329, 124, 27, 200, 260, 120, 230, 136,
        ],
        "kp40plain" => [
            121, 115, 285, 180, 175, 179, 338, 115, 28, 180, 280, 92, 248, 121,
        ],
        "kp40jgl" => [
            128, 124, 282, 185, 178, 184, 330, 124, 27, 183, 276, 103, 247, 129,
        ],
        "kp40mm" => [
            127, 121, 281, 183, 178, 181, 331, 122, 27, 183, 276, 100, 246, 126,
        ],
        "kp40ymh" => [
            125, 113, 286, 170, 179, 177, 338, 112, 28, 182, 278, 90, 230, 115,
        ],
        "kp40fcb" => [
            130, 123, 282, 183, 179, 183, 332, 123, 27, 184, 277, 101, 247, 128,
        ],
        "kp40dch" => [
            121, 124, 284, 187, 176, 186, 335, 125, 28, 181, 278, 102, 248, 130,
        ],
        "kp40mbkt" | "kp40mhfl" => [
            128, 111, 281, 169, 181, 176, 332, 111, 27, 183, 276, 91, 230, 115,
        ],
        "kp40e" => [
            128, 125, 280, 181, 181, 188, 333, 121, 27, 183, 276, 102, 230, 126,
        ],
        "kp50B" | "kp50C" => [
            110, 124, 283, 187, 176, 186, 351, 132, 26, 174, 285, 236, 248, 236,
        ],
        "kp50jxjb" => [
            113, 106, 281, 162, 177, 161, 347, 113, 25, 175, 284, 214, 248, 214,
        ],
        "kp50jxjf" => [
            113, 113, 281, 171, 177, 171, 347, 119, 25, 175, 284, 222, 248, 222,
        ],
        "pangu" => [
            115, 121, 280, 182, 178, 182, 341, 122, 24, 183, 277, 86, 230, 121,
        ],
        "kp70c" => return None,
        k if k.starts_with("kp70") => [
            130, 114, 278, 175, 181, 172, 330, 112, 26, 183, 277, 90, 230, 116,
        ],
        _ => return None,
    };
    Some(Face {
        key,
        lx,
        ly,
        rx,
        ry,
        dx,
        dy,
        fx,
        fy,
        step,
        view_x,
        menu_x,
        nav_y,
        home_x,
        home_y,
    })
}

static PHOTOS: LazyLock<Photos> = LazyLock::new(load);

pub(super) fn photo_available(face: &Face) -> bool {
    PHOTOS.contains_key(face.key)
}

pub fn art(pid: &str, photo: bool) -> (&'static str, Vec<u8>) {
    let Some(face) = face(pid) else {
        return ("", vec![]);
    };
    if photo && let Some(png) = PHOTOS.get(face.key) {
        return ("image/png", png.clone());
    }
    ("", vec![])
}

type Photos = HashMap<String, Vec<u8>>;
fn load() -> Photos {
    for root in system::photo_roots() {
        let Ok(dir) = root.join("resources/app").read_dir() else {
            continue;
        };
        let mut paths = dir
            .flatten()
            .map(|e| e.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("asar"))
                    && path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()))
            })
            .collect::<Vec<_>>();
        paths.sort_unstable();
        for path in paths.into_iter().rev() {
            if let Ok(mut file) = std::fs::File::open(path)
                && let Some(photos) = parse(&mut file)
                && !photos.is_empty()
            {
                return photos;
            }
        }
    }
    Photos::new()
}

// Read only named, embedded PNGs. Never resolve an archive's paths or links.
fn parse(file: &mut (impl Read + Seek)) -> Option<Photos> {
    let total = file.seek(SeekFrom::End(0)).ok()?;
    file.rewind().ok()?;
    let mut header = [0; 16];
    file.read_exact(&mut header).ok()?;
    let word = |i| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
    let (size, n) = (word(4), word(12));
    if word(0) != 4 || !(9..=4_194_304).contains(&size) || !(1..=size - 8).contains(&n) {
        return None;
    }
    let base = u64::from(size) + 8;
    let available = total.checked_sub(base)?;
    let mut index = vec![0; n as usize];
    file.read_exact(&mut index).ok()?;
    let root: Value = serde_json::from_slice(&index).ok()?;
    let third = &root["files"]["third"]["files"];
    let mut photos = Photos::new();
    for group in ["clientv2", "gen3"] {
        let Some(entries) = third[group]["files"]["img"]["files"].as_object() else {
            continue;
        };
        for (name, entry) in entries {
            if photos.len() >= 32 {
                break;
            }
            let plain = group == "gen3" && name == "kpForty.png";
            let key = if plain {
                "kp40plain"
            } else if group == "clientv2" {
                let Some(key) = name
                    .strip_prefix("handle_")
                    .and_then(|s| s.strip_suffix("_img.png"))
                else {
                    continue;
                };
                key
            } else {
                continue;
            };
            if !catalog::MODELS
                .iter()
                .any(|m| m.key == key && m.code != "KP70C")
                || entry.get("link").is_some()
                || entry["unpacked"] == true
            {
                continue;
            }
            let Some(len @ 32..=524288) = entry["size"].as_u64() else {
                continue;
            };
            let Some(offset) = entry["offset"].as_str().and_then(|s| s.parse::<u64>().ok()) else {
                continue;
            };
            if offset > available || len > available - offset {
                continue;
            }
            file.seek(SeekFrom::Start(base + offset)).ok()?;
            let mut data = vec![0; len as usize];
            file.read_exact(&mut data).ok()?;
            let width = u32::from_be_bytes(data[16..20].try_into().unwrap());
            let height = u32::from_be_bytes(data[20..24].try_into().unwrap());
            if data.starts_with(b"\x89PNG\r\n\x1a\n")
                && (width, height) == if plain { (436, 294) } else { (460, 342) }
            {
                photos.insert(key.to_owned(), data);
            }
        }
    }
    Some(photos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Cursor;
    #[test]
    fn unknown_or_vector_requests_never_receive_placeholder_bytes() {
        assert!(art("../", true).1.is_empty());
        assert!(art("5149", false).1.is_empty());
    }

    #[test]
    fn archive_is_bounded_and_names_are_whitelisted() {
        let mut png = vec![0u8; 40];
        png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        png[16..20].copy_from_slice(&460u32.to_be_bytes());
        png[20..24].copy_from_slice(&342u32.to_be_bytes());
        let entries = json!({
            "handle_kp20_img.png":{"size":40,"offset":"0"},
            "handle_kp20eb_img.png":{"size":40,"offset":"-1"},
            "handle_kp70_img.png":{"size":40,"offset":"18446744073709551615"},
            "handle_kp40e_img.png":{"size":40,"offset":"1"},
            "handle_kp70c_img.png":{"size":40,"offset":"0"},
            "handle_kp50B_img.png":{"size":40,"offset":"0","link":"path"},
            "handle_kp50C_img.png":{"size":40,"offset":"0","unpacked":true},
            "handle_fake_img.png":{"size":40,"offset":"0"}
        });
        let index = json!({"files":{"third":{"files":{
            "clientv2":{"files":{"img":{"files":entries}}},
            "gen3":{"files":{"img":{"files":{"kpForty.png":{"size":40,"offset":"0"}}}}}
        }}}})
        .to_string();
        let n = index.len() as u32;
        let mut archive = [4, n + 8, n + 4, n]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        archive.extend(index.as_bytes());
        archive.extend(&png);
        let images = parse(&mut Cursor::new(&archive)).unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!(images["kp20"], png);
        // The plain KP40 image has a different source size and directory.
        let base = 16 + n as usize;
        archive[base + 16..base + 20].copy_from_slice(&436u32.to_be_bytes());
        archive[base + 20..base + 24].copy_from_slice(&294u32.to_be_bytes());
        let plain = parse(&mut Cursor::new(&archive)).unwrap();
        assert_eq!(plain.len(), 1);
        assert!(plain.contains_key("kp40plain"));
        archive[base] = 0;
        assert!(parse(&mut Cursor::new(&archive)).unwrap().is_empty());
        archive[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse(&mut Cursor::new(&archive)).is_none());
    }
}
