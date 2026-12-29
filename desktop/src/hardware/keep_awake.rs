// SPDX-License-Identifier: GPL-3.0-only
//! A tray-owned heartbeat, independent of the browser and haptic sessions.
use super::{discovery, native::Receiver};
use crate::{App, config};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum State {
    #[default]
    Waiting,
    Off,
    Vendor,
    Multiple,
    NoReply,
    Replied(Instant),
    Unavailable,
}

impl State {
    fn responding(self, now: Instant) -> bool {
        matches!(self, Self::Replied(at) if now.saturating_duration_since(at) < Duration::from_secs(4))
    }

    fn label(self, now: Instant) -> &'static str {
        match self {
            Self::Waiting => "等待连接，请按 Home 键唤醒手柄",
            Self::Off => "已关闭，手柄按原设置休眠",
            Self::Vendor => "北通智控正在运行，已暂停心跳",
            Self::Multiple => "检测到多个同型号接收器，请只连接一台",
            Self::Replied(_) if self.responding(now) => "已收到手柄心跳回复",
            Self::Replied(_) | Self::NoReply => "未收到心跳回复，正在重试",
            Self::Unavailable => "防休眠服务不可用，请重启程序",
        }
    }
}

fn connect() -> Result<Receiver, State> {
    let paths = discovery::receiver_paths().map_err(|_| State::NoReply)?;
    if paths.is_empty() {
        return Err(State::Waiting);
    }
    let mut valid = paths.iter().filter_map(|path| Receiver::open(path).ok());
    let link = valid.next().ok_or(State::NoReply)?;
    if valid.next().is_some() {
        return Err(State::Multiple);
    }
    Ok(link)
}

// None from ping means a foreground operation has priority. Keep the same
// handle across those ticks, including the transition into a HidHide session.
fn tick<T>(
    keep: &KeepAwake,
    receiver: &mut Option<T>,
    vendor_running: impl FnOnce() -> bool,
    open: impl FnOnce() -> Result<T, State>,
    ping: impl FnOnce(&T) -> Option<bool>,
) {
    if !keep.enabled() {
        *receiver = None;
        return;
    }
    if vendor_running() {
        *receiver = None;
        keep.report(State::Vendor);
        return;
    }
    if receiver.is_none() {
        match open() {
            Ok(link) => *receiver = Some(link),
            Err(state) => return keep.report(state),
        }
    }
    match receiver.as_ref().and_then(ping) {
        Some(true) => keep.report(State::Replied(Instant::now())),
        Some(false) => {
            *receiver = None;
            keep.report(State::NoReply);
        }
        None => (),
    }
}

#[derive(Default)]
pub(crate) struct KeepAwake(Mutex<State>);

impl KeepAwake {
    pub fn set(&self, enabled: bool) {
        {
            let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if !enabled {
                *state = State::Off;
            } else if *state == State::Off {
                *state = State::Waiting;
            }
        }
        // The HID monitor's battery query is independent of the tray STATUS
        // heartbeat. Keep its opt-out in lockstep with the saved option.
        super::monitor::set_keep_awake(enabled);
    }

    fn enabled(&self) -> bool {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) != State::Off
    }

    fn report(&self, next: State) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if *state != State::Off {
            *state = next;
        }
    }

    pub fn status(&self) -> Value {
        let state = *self.0.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        json!({"enabled": state != State::Off, "responding": state.responding(now), "message": state.label(now)})
    }

    pub fn start(app: &Arc<App>) {
        // A missing option defaults on. A read error must not override an opt-out.
        app.keep_awake.set(
            config::read(&app.root, &Value::Null, "options").is_ok_and(|o| o["keepAwake"] == true),
        );
        let owner = Arc::downgrade(app);
        if thread::Builder::new()
            .name("kp70c-heartbeat".into())
            .spawn(move || {
                let mut receiver = None;
                loop {
                    let Some(app) = owner.upgrade() else { break };
                    if app.closing.load(Ordering::Acquire) {
                        receiver = None;
                    } else {
                        tick(
                            &app.keep_awake,
                            &mut receiver,
                            discovery::vendor_running,
                            connect,
                            |link| {
                                let _guard = app.poll_device()?;
                                if !app.keep_awake.enabled() || app.closing.load(Ordering::Acquire)
                                {
                                    return None;
                                }
                                Some(link.ping().unwrap_or(false))
                            },
                        );
                    }
                    drop(app);
                    thread::sleep(Duration::from_millis(if receiver.is_some() {
                        500
                    } else {
                        1500
                    }));
                }
            })
            .is_err()
        {
            app.keep_awake.report(State::Unavailable);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handle_survives_idle_and_busy_ticks_but_not_disconnect_vendor_or_opt_out() {
        let keep = KeepAwake::default();
        let mut link = None;
        tick(
            &keep,
            &mut link,
            || false,
            || Err(State::Waiting),
            |_| panic!(),
        );
        assert_eq!(keep.status()["responding"], false);
        tick(&keep, &mut link, || false, || Ok(1), |_| Some(true));
        assert_eq!(keep.status()["responding"], true);
        tick(&keep, &mut link, || false, || panic!(), |_| None);
        assert_eq!(link, Some(1));
        tick(&keep, &mut link, || false, || panic!(), |_| Some(false));
        assert!(link.is_none());
        assert_eq!(keep.status()["responding"], false);
        tick(&keep, &mut link, || false, || Ok(2), |_| Some(true));
        tick(&keep, &mut link, || true, || panic!(), |_| panic!());
        assert!(link.is_none());
        tick(&keep, &mut link, || false, || Ok(3), |_| Some(true));
        keep.set(false);
        tick(&keep, &mut link, || panic!(), || panic!(), |_| panic!());
        assert!(link.is_none());
    }
    #[test]
    fn disabling_discards_inflight_replies_and_old_success_expires() {
        let keep = KeepAwake::default();
        let now = Instant::now();
        assert!(keep.enabled());
        keep.set(false);
        keep.report(State::Replied(now));
        assert_eq!(keep.status()["enabled"], false);
        keep.set(true);
        assert_eq!(keep.status()["message"], State::Waiting.label(now));
        assert_ne!(
            State::Replied(now).label(now),
            State::Replied(now).label(now + Duration::from_secs(5))
        );
    }
}
