#[cfg(windows)]
mod adaptive;
#[cfg(windows)]
mod dsp;
#[cfg(windows)]
mod protocol;
#[cfg(windows)]
mod rhythm;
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
