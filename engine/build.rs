// SPDX-License-Identifier: GPL-3.0-only
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=src/SettingsLayout.cs");
    let mut rust = String::new();
    for line in include_str!("src/SettingsLayout.cs").lines() {
        if let Some(field) = line.trim().strip_prefix("internal const int ") {
            let (name, number) = field
                .trim_end_matches(';')
                .split_once('=')
                .expect("invalid settings field");
            let value: usize = number
                .trim()
                .parse()
                .expect("expected decimal byte offset or count");
            rust.push_str(&format!("pub const {}: usize = {value};\n", name.trim()));
        }
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("layout.rs");
    fs::write(output, rust).unwrap();
}
