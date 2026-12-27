// SPDX-License-Identifier: GPL-3.0-only
use std::{
    io::{self, Write},
    sync::{
        OnceLock,
        mpsc::{self, SyncSender},
    },
    time::Duration,
};

enum Message {
    Line(String),
    Drain(mpsc::Sender<()>),
}
static PIPE: OnceLock<SyncSender<Message>> = OnceLock::new();

fn pipe() -> &'static SyncSender<Message> {
    PIPE.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel(16);
        let _ = std::thread::Builder::new()
            .name("telemetry".into())
            .spawn(move || {
                for message in rx {
                    match message {
                        Message::Line(line) => {
                            if writeln!(io::stdout(), "{line}").is_err() {
                                break;
                            }
                        }
                        Message::Drain(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            });
        tx
    })
}

pub(super) fn level(line: String) {
    let _ = pipe().try_send(Message::Line(line));
}

pub(super) fn control(line: String) -> super::Result<()> {
    pipe()
        .send(Message::Line(line))
        .map_err(|_| "Telemetry pipe unavailable.".into())
}

pub(super) fn flush() {
    if let Some(tx) = PIPE.get() {
        let (done, rx) = mpsc::channel();
        if tx.try_send(Message::Drain(done)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_millis(100));
        }
    }
}
