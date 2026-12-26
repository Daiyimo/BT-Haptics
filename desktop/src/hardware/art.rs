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

pub fn art(pid: &str, photo: bool) -> (&'static str, Vec<u8>) {
    static PHOTOS: LazyLock<Photos> = LazyLock::new(load);
    let Some(face) = face(pid) else {
        return ("", vec![]);
    };
    if photo && let Some(png) = PHOTOS.get(face.key) {
        return ("image/png", png.clone());
    }
    ("image/svg+xml", draw(&face).into_bytes())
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

fn draw(f: &Face) -> String {
    let (light, base, shade, trim) = match f.key {
        "kp20eb" | "kp40dch" => ("#53545a", "#24252b", "#0b0d11", "#c8ced5"),
        "kp20zhs" => ("#f0efed", "#656565", "#212025", "#e5273b"),
        "kp40mm" => ("#9995a1", "#48464f", "#13161b", "#e5273b"),
        "kp40jgl" => ("#fff", "#cedfeb", "#7897bb", "#4dcaff"),
        "kp40fcb" => ("#fff", "#f3eeea", "#cdbfb7", "#bc9754"),
        "kp40mbkt" => ("#cceaff", "#457bd9", "#173f8c", "#9ae4ff"),
        "kp40mhfl" => ("#ffd5be", "#d34c4d", "#792237", "#ffcd80"),
        "kp50C" => ("#edf8ff", "#c6d7f1", "#b285d1", "#9d64de"),
        "kp50jxjb" => ("#fff", "#dddde6", "#898992", "#fd751c"),
        "kp50jxjf" => ("#fff0f2", "#f1a9b0", "#c45866", "#b91e65"),
        "kp70a1" => ("#ff7467", "#ce2f30", "#570d18", "#ffda86"),
        "kp70cbh" => ("#75ffed", "#00cdd4", "#ffe046", "#ffe571"),
        "kp70cah" => ("#f64749", "#ae252c", "#14151b", "#efbd80"),
        "kp70cnh" => ("#ffb2ce", "#fb507e", "#16cadd", "#ffc783"),
        "kp70cxh" => ("#fff", "#f8b7ce", "#c16d8b", "#ffebdb"),
        _ => (
            "#fff",
            "#efeff1",
            "#b3b4bb",
            if f.key == "kp40e" {
                "#c9a467"
            } else {
                "#f21d34"
            },
        ),
    };
    let screen = f.key.starts_with("kp50");
    let vent = f.key.starts_with("kp70");
    let dark = matches!(
        f.key,
        "kp20eb" | "kp20zhs" | "kp40mm" | "kp40dch" | "kp70a1" | "kp70cah"
    );
    let elite = matches!(f.key, "kp40e" | "kp20eb");
    let graphic = matches!(
        f.key,
        "kp40mbkt" | "kp40mhfl" | "kp20zhs" | "kp40mm" | "kp70a1"
    ) || f.key.starts_with("kp70c");
    let (ink, cap, upper, lower) = if dark {
        ("#fcfcff", "#303036", "#626268", "#101014")
    } else {
        ("#74757d", "#f3f3f5", "#fff", "#b4b5bb")
    };
    let body = if screen {
        "M230 41H157L141 30Q100 28 76 80Q42 161 37 233Q35 289 72 305Q84 310 96 295L142 257Q151 250 174 250H286Q309 250 318 257L364 295Q376 310 388 305Q425 289 423 233Q418 161 384 80Q360 28 319 30L303 41Z"
    } else if vent {
        "M230 44H159Q83 46 75 93Q43 174 39 242Q37 292 72 305Q80 309 86 302L146 235Q153 227 165 227H295Q307 227 314 235L374 302Q380 309 388 305Q423 292 421 242Q417 174 385 93Q377 46 301 44Z"
    } else {
        "M230 52H169Q98 50 80 82C54 130 22 231 35 279Q42 302 62 308Q74 312 90 293L136 245Q144 236 163 236H297Q316 236 324 245L370 293Q386 312 398 308Q418 302 425 279C438 231 406 130 380 82Q362 50 291 52Z"
    };
    let grip = if screen {
        format!(
            r##"<path d="M49 181L99 230 79 282 51 270Z" fill="#2d2e39"/>
        <path d="M49 181L101 223 98 232 46 200Z" fill="{trim}"/>
        <path d="M53 238L80 259 60 254Z" fill="#090916"/><circle cx="80" cy="270" r="6" fill="url(#steel)"/>"##
        )
    } else if vent {
        r##"<path d="M73 147L139 215 80 294Q49 284 48 246Z" fill="none" stroke="#000" stroke-opacity=".15" stroke-width="4"/>
        <path d="M56 226L111 241 91 260 60 252Z" fill="#22232c"/><path d="M61 240L99 250" stroke="#61626b" stroke-width="6"/>
        <rect x="72" y="272" width="22" height="9" rx="4" fill="#000" opacity=".18" transform="rotate(25 83 276)"/>"##.to_owned()
    } else {
        let texture = if elite { "#232327" } else { "url(#grain)" };
        format!(
            r##"<path d="M41 124L109 211 39 300 10 250Z" fill="{texture}"/>
        <path d="M46 130L109 211 41 293" fill="none" stroke="#070820" stroke-opacity=".18" stroke-width="1.6"/>
        <path d="M72 178L98 206" stroke="{trim}" stroke-width="5" stroke-linecap="round"/>
        <path d="M71 176L96 203" stroke="white" stroke-opacity=".72" stroke-width="2" stroke-linecap="round"/>"##
        )
    };
    let display = if screen {
        format!(
            r##"<path d="M143 31Q230 40 317 31L298 122Q296 141 279 142H181Q164 141 162 122Z" fill="#111217" stroke="#575866" stroke-width="2"/>
        <path d="M151 36L198 136H168Z" fill="white" opacity=".12"/>
        <path d="M186 93H202L211 74 220 110 231 54 241 98 252 76 260 93H274" fill="none" stroke="{trim}" stroke-width="2"/>
        <text x="230" y="127" font-size="10" fill="white" letter-spacing="3">KUNPENG 50</text>
        <rect x="195" y="{}" width="34" height="12" fill="url(#cap)" stroke="#64666a" rx="4"/>"##,
            f.nav_y - 6
        )
    } else {
        String::new()
    };
    let motif = if graphic {
        format!(
            r##"<path fill="none" stroke="{trim}" stroke-width="8" d="M32 259L146 87 15 176M304 263L422 129 347 261 432 199"/>
        <path fill="none" stroke="#fff" stroke-width="2" d="M26 243L151 75M32 265L169 74M301 254L433 116M348 274L429 196"/>
        <path d="M40 251L111 195 53 302M395 131L333 233 423 187" fill="#fff" opacity=".38"/>"##
        )
    } else {
        String::new()
    };
    let mut keys = String::new();
    for (x, y, label) in [
        (f.fx, f.fy + f.step, "A"),
        (f.fx + f.step, f.fy, "B"),
        (f.fx - f.step, f.fy, "X"),
        (f.fx, f.fy - f.step, "Y"),
    ] {
        keys.push_str(&format!(r##"<g transform="translate({x} {y})"><circle cx="1" cy="2" r="13" fill="#101017" opacity=".45"/>
        <circle r="12.4" fill="url(#cap)" stroke="#73747b" stroke-width=".65"/><text y="4" fill="{ink}" font-size="12">{label}</text></g>"##));
    }
    for (x, y, label) in [
        (f.view_x, f.nav_y, "↩"),
        (f.menu_x, f.nav_y, "≡"),
        (f.home_x, f.home_y, "⌂"),
    ] {
        keys.push_str(&format!(r##"<g transform="translate({x} {y})"><rect x="-12" y="-6" width="24" height="12" rx="4" stroke="#75757c" stroke-width=".7" fill="url(#cap)"/>
        <text y="3" fill="{ink}" font-size="9">{label}</text></g>"##));
    }
    let logo_y = if screen {
        155
    } else if f.key == "kp20eb" {
        91
    } else {
        f.nav_y - 6
    };
    let scale = if screen { ".55" } else { "1" };
    let logo = if dark { "#fff" } else { trim };
    let rim = if elite || dark { trim } else { cap };
    let stick = if elite { "#212126" } else { cap };
    let accent = if elite { trim } else { "#87878d" };
    let Face {
        lx,
        ly,
        rx,
        ry,
        dx,
        dy,
        ..
    } = f;
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="920" height="684" viewBox="0 0 460 342" font-family="Segoe UI,sans-serif" text-anchor="middle" font-weight="600">
    <defs>
    <linearGradient id="shell" x2=".25" y2="1"><stop stop-color="{light}"/><stop offset=".44" stop-color="{base}"/><stop offset="1" stop-color="{shade}"/></linearGradient>
    <linearGradient id="steel"><stop stop-color="#373944"/><stop offset=".18" stop-color="#fcfcff"/><stop offset=".48" stop-color="#83838a"/><stop offset=".7" stop-color="#dedee0"/><stop offset="1" stop-color="#38393f"/></linearGradient>
    <radialGradient id="cap" cx=".4" cy=".25" r=".83"><stop stop-color="{upper}"/><stop offset=".77" stop-color="{cap}"/><stop offset="1" stop-color="{lower}"/></radialGradient>
    <radialGradient id="edge" r=".65"><stop offset=".68" stop-color="#10111b" stop-opacity="0"/><stop offset=".93" stop-color="#070811" stop-opacity=".28"/><stop offset="1" stop-color="white" stop-opacity=".7"/></radialGradient>
    <radialGradient id="shadow"><stop offset=".46" stop-color="#000" stop-opacity=".6"/><stop offset="1" stop-color="#000" stop-opacity="0"/></radialGradient>
    <pattern id="grain" width="3" height="3" patternUnits="userSpaceOnUse"><rect width="3" height="3" fill="#000" opacity=".11"/><circle r=".82" cx="1" cy="1" fill="#000" opacity=".21"/><circle r=".65" cx="2" cy="2" fill="#fff" opacity=".65"/></pattern>
    <path id="body" d="{body}"/><clipPath id="bounds"><use href="#body"/></clipPath>
    <g id="grip">
        <path d="M88 76L96 51Q110 34 166 38L181 53Z" fill="url(#steel)" stroke="#575863"/>
        <path d="M97 58Q134 43 168 47" fill="none" stroke="{cap}" stroke-width="5"/>
    </g>
    <g id="side">{grip}</g>
    <g id="stick">
        <ellipse cx="4" cy="7" rx="44" ry="43" fill="url(#shadow)"/>
        <circle r="35" fill="url(#steel)" stroke="#66666d"/>
        <circle r="32" fill="url(#grain)" stroke="{rim}" stroke-width="2.2"/>
        <circle r="28" fill="#16171b"/><circle r="26" fill="url(#steel)"/>
        <circle r="23" fill="{stick}" stroke="#303138"/>
        <circle r="19" stroke="{accent}" fill="url(#shadow)" fill-opacity=".3" stroke-width="1.5"/>
        <circle r="16" stroke="white" stroke-opacity=".4" stroke-width=".7" fill="none"/>
    </g>
    </defs>
    <use href="#grip"/><use href="#grip" transform="translate(460) scale(-1 1)"/>
    <use href="#body" fill="url(#shell)" stroke="{shade}" stroke-width="1.4"/>
    <g clip-path="url(#bounds)">
        <use href="#side"/><use href="#side" transform="translate(460) scale(-1 1)"/>
        <g opacity=".62">{motif}</g>
        <use href="#body" fill="url(#edge)" stroke="#10101a" stroke-opacity=".13" stroke-width="5"/>
        <use href="#body" fill="none" stroke="white" stroke-opacity=".48" stroke-width="2"/>
    </g>
    {display}
    <g transform="translate(230 {logo_y}) scale({scale})" stroke="{logo}" stroke-width="3.7" stroke-linecap="round">
        <path d="M-17-7H-7M7-7H17M-21 0H21M-19 7H-8M8 7H19"/>
    </g>
    <use href="#stick" x="{lx}" y="{ly}"/><use href="#stick" x="{rx}" y="{ry}"/>
    <g transform="translate({dx} {dy})">
        <circle cx="4" cy="6" r="43" fill="url(#shadow)"/>
        <path d="M-13-32H13L32-13V13L13 32H-13L-32 13V-13Z" fill="url(#cap)" stroke="#65666d"/>
        <path d="M-12-31H12V31H-12Z" fill="#666672" opacity=".12"/>
        <path d="M-31-12H31V12H-31Z" fill="#777780" opacity=".17"/>
        <path d="M-4-20L0-24 4-20M-4 20L0 24 4 20M-20-4L-24 0 -20 4M20-4L24 0 20 4" fill="none" stroke="{ink}" stroke-width="1.6"/>
    </g>{keys}</svg>"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Cursor;
    #[test]
    fn centers_and_asset_paths() {
        for m in catalog::MODELS {
            for pid in m.pids {
                let Some(f) = face(pid) else {
                    assert_eq!(m.code, "KP70C");
                    continue;
                };
                let svg = draw(&f);
                assert!(svg.contains("viewBox=\"0 0 460 342\""));
                assert!(svg.contains(&format!("translate({} {})", f.fx, f.fy + f.step)));
                assert!(svg.split("href=\"").skip(1).all(|s| s.starts_with('#')));
            }
        }
        assert!(art("../", true).1.is_empty());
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
