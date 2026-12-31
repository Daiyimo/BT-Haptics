// SPDX-License-Identifier: GPL-3.0-only
use std::{
    io::{self, Write},
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering::Relaxed},
        mpsc::{self, Sender},
    },
    time::Duration,
};

enum Message {
    Level(String),
    Control(String),
    Drain(Sender<()>),
}
static PIPE: OnceLock<Option<Sender<Message>>> = OnceLock::new();
static QUEUED: AtomicUsize = AtomicUsize::new(0);

// libtest owns stdout for named test results. Background
// diagnostics can otherwise split that exact line even when the parent
// already captures stderr separately. Keep all real-build control and
// telemetry on stdout; only unit-test diagnostics use stderr.
#[cfg(test)]
fn write_line(line: &str) -> io::Result<()> {
    writeln!(io::stderr(), "{line}")
}

#[cfg(not(test))]
fn write_line(line: &str) -> io::Result<()> {
    writeln!(io::stdout(), "{line}")
}

fn pipe() -> Option<&'static Sender<Message>> {
    PIPE.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("telemetry".into())
            .spawn(move || {
                for message in rx {
                    let line = match message {
                        Message::Level(line) => {
                            QUEUED.fetch_sub(1, Relaxed);
                            line
                        }
                        Message::Control(line) => line,
                        Message::Drain(done) => {
                            let _ = done.send(());
                            continue;
                        }
                    };
                    if write_line(&line).is_err() {
                        break;
                    }
                }
            })
            .ok()
            .map(|_| tx)
    })
    .as_ref()
}

// Bound periodic samples only. Transitions and the end-of-stream barrier must
// retain FIFO order even when the level quota is exhausted.
pub(super) fn level(line: String) {
    if let Some(tx) = pipe() {
        if QUEUED.fetch_add(1, Relaxed) >= 16 || tx.send(Message::Level(line)).is_err() {
            QUEUED.fetch_sub(1, Relaxed);
        }
    } else {
        let _ = write_line(&line);
    }
}

pub(super) fn control(line: String) -> super::Result<()> {
    if let Some(tx) = pipe() {
        tx.send(Message::Control(line))
            .map_err(|_| "Telemetry pipe unavailable.")?;
    } else {
        write_line(&line)?;
    }
    Ok(())
}

pub(super) fn flush() {
    if let Some(Some(tx)) = PIPE.get() {
        let (done, rx) = mpsc::channel();
        if tx.send(Message::Drain(done)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_millis(100));
        }
    }
}
