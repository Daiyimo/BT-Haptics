// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
#[cfg(windows)]
mod adaptive;
#[cfg(windows)]
#[allow(dead_code)]
mod capability;
#[cfg(windows)]
mod conditioning;
#[cfg(windows)]
mod dsp;
#[cfg(windows)]
mod effect_rack;
#[cfg(windows)]
mod flydigi_ds;
#[cfg(windows)]
mod flydigi_ds_ipc;
#[cfg(windows)]
mod flydigi_lease;
#[cfg(windows)]
mod protocol;
#[cfg(windows)]
mod rhythm;
#[cfg(windows)]
mod sound;
#[cfg(windows)]
mod voice;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    match win::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The BT Haptics worker requires Windows.");
}
