// SPDX-License-Identifier: GPL-3.0-only
use std::{env, fs, path::PathBuf};
fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let web = PathBuf::from("../src/BT-Haptics.Web/wwwroot");
    println!("cargo:rerun-if-changed={}", web.display());
    println!("cargo:rerun-if-changed=../src/BT-Haptics.Web/tray.ico");
    winresource::WindowsResource::new()
        .set_icon("../src/BT-Haptics.Web/tray.ico")
        .set("ProductName", "BT-Haptics")
        .set("FileDescription", "BT-Haptics")
        .compile()
        .unwrap();
    let mut routes = String::from("match name {\n");
    let mut assets: Vec<_> = fs::read_dir(web)
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    println!("cargo:rerun-if-env-changed=BT_LOCAL_ART");
    assets.retain(|p| {
        !matches!(
            p.file_name().unwrap().to_str().unwrap(),
            "device-kp70c.jpg" | "favicon.svg"
        )
    });
    if env::var_os("CARGO_FEATURE_LOCAL_ART").is_some() {
        let folder = PathBuf::from(env::var_os("BT_LOCAL_ART").expect("Missing local artwork"));
        for n in ["device-kp70c.jpg", "favicon.svg"] {
            let file = folder.join(n);
            println!("cargo:rerun-if-changed={}", file.display());
            assets.push(file);
        }
    }
    assets.sort();
    for p in assets {
        let n = p.file_name().unwrap().to_str().unwrap();
        if matches!(p.extension().and_then(|e| e.to_str()), Some("png" | "svg"))
            && !matches!(
                n,
                "public-pad.svg"
                    | "kunpeng706d.png"
                    | "ds5.png"
                    | "favicon.svg"
                    | "flydigi-apex5-generic.svg"
            )
        {
            continue;
        }
        if n == "game-levels.js"
            || n.starts_with("controller-")
            || (matches!(n, "device-kp70c.jpg" | "favicon.svg")
                && env::var_os("CARGO_FEATURE_LOCAL_ART").is_none())
        {
            continue;
        }
        let mime = match p.extension().and_then(|s| s.to_str()) {
            Some("js") => "text/javascript",
            Some("png") => "image/png",
            Some("css") => "text/css",
            Some("svg") => "image/svg+xml",
            Some("jpg") if n == "device-kp70c.jpg" => "image/jpeg",
            _ => continue,
        };
        routes += &format!(
            "{n:?}=>Some(({mime:?},include_bytes!({:?}) as &[u8])),\n",
            p.canonicalize().unwrap()
        );
    }
    routes += "_=>None}";
    fs::write(out.join("assets.rs"), routes).unwrap();
    let mut payloads = String::new();
    for (var, name) in [
        ("ENGINE", "bt-haptics-engine.exe"),
        ("PAD", "KunpengBridge.Preview.exe"),
        ("VIIPER", "libVIIPER.dll"),
    ] {
        let key = format!("BT_EMBED_{var}");
        println!("cargo:rerun-if-env-changed={key}");
        let path = env::var_os(&key).map(PathBuf::from).or_else(|| {
            (var == "ENGINE").then(|| PathBuf::from("../engine/target/release").join(name))
        });
        let source = if let Some(path) = path.filter(|p| p.is_file()) {
            println!("cargo:rerun-if-changed={}", path.display());
            format!("include_bytes!({:?})", path.canonicalize().unwrap())
        } else {
            assert!(
                env::var("PROFILE").unwrap() != "release"
                    || (var != "ENGINE" && env::var_os("CARGO_FEATURE_FULL").is_none()),
                "Missing {name}, run tools/publish.ps1"
            );
            "&[]".into()
        };
        // One static include_bytes per component; the tuple retains the
        // existing MIME/name contract without embedding the payload twice.
        payloads += &format!("static {var}: (&str,&[u8]) = ({name:?},{source});\n");
    }
    fs::write(out.join("bundle.rs"), payloads).unwrap();
}
