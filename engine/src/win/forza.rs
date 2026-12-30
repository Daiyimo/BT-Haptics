// SPDX-License-Identifier: GPL-3.0-only
//! Shared public Forza wire parser with the original North six-position cue composer.
//! The Horizon extension shifts the dashboard fields 12 bytes past Motorsport's.
use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    time::{Duration, Instant},
};

use super::forza_telemetry::{DrivingFrame, Format, Packet, decode};
const EXPIRY: Duration = Duration::from_millis(super::forza_telemetry::TTL_MS);

#[derive(Clone, Copy)]
struct Frame {
    tick: u32,
    gear: u8,
    suspension: [f32; 4],
    slip: [f32; 4],
    speed: f32,
    throttle: f32,
    brake: f32,
    has_dash: bool,
}

impl Frame {
    fn from_frame(f: DrivingFrame) -> Self {
        let dash = f.dash;
        Self {
            tick: f.tick,
            gear: dash.map_or(0, |d| d.gear),
            suspension: f.suspension_m,
            slip: f.slip,
            speed: f.speed_mps,
            throttle: dash.map_or(0., |d| f32::from(d.accel) / 255.),
            brake: dash.map_or(0., |d| f32::from(d.brake) / 255.),
            has_dash: dash.is_some(),
        }
    }
    #[cfg(test)]
    fn parse(bytes: &[u8]) -> Option<Self> {
        match decode(Format::Horizon5Dash324, bytes).ok()? {
            Packet::Driving(f) => Some(Self::from_frame(f)),
            _ => None,
        }
    }
}

pub(super) struct Race {
    format: Format,
    sender: Option<SocketAddr>,
    sender_port: u16,
    last_poll: Option<Instant>,
    last: Option<(Frame, Instant)>,
    last_tick: Option<u32>,
    shift: Option<Instant>,
    impacts: [Option<(Instant, f32)>; 2],
    phase: &'static str,
    accepted: u64,
    rejected: u64,
}
impl Default for Race {
    fn default() -> Self {
        Self::new(Format::Horizon5Dash324, 0)
    }
}
impl Race {
    pub fn new(format: Format, sender_port: u16) -> Self {
        Self {
            format,
            sender: None,
            sender_port,
            last_poll: None,
            last: None,
            last_tick: None,
            shift: None,
            impacts: [None; 2],
            phase: "waiting",
            accepted: 0,
            rejected: 0,
        }
    }
    pub fn fresh_at(&self, now: Instant) -> bool {
        self.last.is_some_and(|(_, t)| {
            now.checked_duration_since(t)
                .is_some_and(|age| age < EXPIRY)
        })
    }
    pub fn active(&self) -> bool {
        self.last.is_some()
    }

    pub fn status(&self) -> (&'static str, u64, u64) {
        (self.phase, self.accepted, self.rejected)
    }
    pub fn expire(&mut self) {
        self.stop();
        self.phase = "stale";
    }

    // Dashboard only. The haptic path continues to use the original floats.
    pub(super) fn dashboard(&self) -> Option<[u16; 4]> {
        let (frame, _) = self.last?;
        if !frame.has_dash {
            return None;
        }
        Some([
            (frame.speed * 3.6).round() as u16,
            u16::from(frame.gear),
            (frame.throttle * 100.).round() as u16,
            (frame.brake * 100.).round() as u16,
        ])
    }

    fn stop(&mut self) {
        self.last = None;
        self.shift = None;
        self.impacts = [None; 2];
    }

    fn accept(&mut self, bytes: &[u8], now: Instant) {
        let current = match decode(self.format, bytes) {
            Ok(Packet::Driving(f)) => Frame::from_frame(f),
            Ok(Packet::RaceOff { tick }) => {
                if self.last_tick.is_none_or(|last| forward(last, tick)) {
                    self.last_tick = Some(tick);
                    self.accepted = self.accepted.saturating_add(1);
                } else {
                    self.rejected = self.rejected.saturating_add(1);
                }
                self.stop();
                self.phase = "race-off";
                return;
            }
            Err(_) => {
                self.stop();
                self.phase = "invalid";
                self.rejected = self.rejected.saturating_add(1);
                return;
            }
        };
        // Never rearm the old session with stale/reverse ticks after expiry.
        if self
            .last_tick
            .is_some_and(|last| !forward(last, current.tick))
        {
            self.rejected = self.rejected.saturating_add(1);
            return;
        }
        if let Some((prev, _)) = self.last
            && current.tick.wrapping_sub(prev.tick) < 150
            && current.speed > 2.
        {
            if current.gear != prev.gear && current.gear > 0 && prev.gear > 0 {
                self.shift = Some(now);
            }
            for (side, impact) in self.impacts.iter_mut().enumerate() {
                let jump = |i: usize| (current.suspension[i] - prev.suspension[i]).abs();
                let hit = ((jump(side).max(jump(side + 2)) - 0.012) * 22.).clamp(0., 1.);
                if hit > 0. {
                    *impact = Some((now, hit));
                }
            }
        }
        self.last_tick = Some(current.tick);
        self.last = Some((current, now));
        self.accepted = self.accepted.saturating_add(1);
        self.phase = "active";
    }

    fn sender_allowed(&self, addr: SocketAddr) -> bool {
        addr.ip() == IpAddr::V4(Ipv4Addr::LOCALHOST)
            && (self.sender_port == 0 || addr.port() == self.sender_port)
            && self.sender.is_none_or(|p| p == addr)
    }
    pub fn clear(&mut self, socket: &UdpSocket, buffer: &mut [u8], now: Instant) -> io::Result<()> {
        self.stop();
        self.phase = "waiting";
        self.last_poll = Some(now);
        // Drain queued data at epoch boundaries; retain the pinned source's tick
        // watermark, never select a sender from an old startup backlog.
        for _ in 0..64 {
            match socket.recv_from(buffer) {
                Ok((n, addr)) => {
                    if self.sender == Some(addr)
                        && let Ok(packet) = decode(self.format, &buffer[..n])
                    {
                        let tick = match packet {
                            Packet::Driving(f) => f.tick,
                            Packet::RaceOff { tick } => tick,
                        };
                        if self.last_tick.is_none_or(|last| forward(last, tick)) {
                            self.last_tick = Some(tick);
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            }
        }
        match socket.peek_from(buffer) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(()),
            Err(e) => Err(e),
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Forza source queue did not drain",
            )),
        }
    }
    pub fn poll(
        &mut self,
        socket: &UdpSocket,
        buffer: &mut [u8],
        now: Instant,
    ) -> io::Result<[f32; 6]> {
        if self
            .last_poll
            .is_some_and(|at| now.saturating_duration_since(at) >= EXPIRY)
        {
            self.clear(socket, buffer, now)?;
            self.phase = "stale";
            return Ok([0.; 6]);
        }
        self.last_poll = Some(now);
        if self.last.is_some() && !self.fresh_at(now) {
            self.expire();
        }
        let mut count = 0;
        let mut off = false;
        for _ in 0..16 {
            match socket.recv_from(buffer) {
                Ok((n, addr)) => {
                    count += 1;
                    if !self.sender_allowed(addr) {
                        self.rejected = self.rejected.saturating_add(1);
                        continue;
                    }
                    let parsed = decode(self.format, &buffer[..n]);
                    if self.sender.is_none() {
                        if !matches!(parsed, Ok(Packet::Driving(_))) {
                            self.rejected = self.rejected.saturating_add(1);
                            continue;
                        }
                        self.sender = Some(addr);
                    }
                    off |= matches!(parsed, Ok(Packet::RaceOff { .. }));
                    self.accept(&buffer[..n], now);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        if count == 16 {
            match socket.peek_from(buffer) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
                Ok(_) => {
                    self.stop();
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Forza receive budget exceeded",
                    ));
                }
            }
        }
        if off {
            self.stop();
            self.phase = "race-off";
        }
        Ok(self.levels(now))
    }
    fn levels(&self, now: Instant) -> [f32; 6] {
        let Some((f, time)) = self.last else {
            return [0.; 6];
        };
        if f.speed < 2. || now.duration_since(time) >= EXPIRY {
            return [0.; 6];
        }
        let decay =
            |t: Instant, ms: f32| (1. - now.duration_since(t).as_secs_f32() * 1000. / ms).max(0.);
        let shift = self.shift.map_or(0., |t| 0.65 * decay(t, 75.));
        let mut out = [0.; 6];
        for side in 0..2 {
            out[side] = shift;
            if let Some((t, energy)) = self.impacts[side] {
                out[side] = shift.max(energy * decay(t, 55.));
                out[side + 2] = energy * decay(t, 140.);
            }
        }
        // These are pedal-conditioned slip estimates, not an ABS status bit.
        let slip = f.slip.into_iter().map(f32::abs).fold(0., f32::max);
        let severity = ((slip - 0.12) * 2.).clamp(0., 1.);
        out[4] = severity * f.brake;
        out[5] = severity * f.throttle;
        out
    }
}

fn forward(last: u32, next: u32) -> bool {
    let d = next.wrapping_sub(last);
    d > 0 && d <= i32::MAX as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn sample_for_audit(tick: u32, gear: u8) -> [u8; 324] {
        let mut b = [0; 324];
        b[0] = 1;
        b[8..12].copy_from_slice(&8000f32.to_le_bytes());
        b[12..16].copy_from_slice(&800f32.to_le_bytes());
        b[16..20].copy_from_slice(&2000f32.to_le_bytes());
        b[4..8].copy_from_slice(&tick.to_le_bytes());
        b[256..260].copy_from_slice(&30f32.to_le_bytes());
        b[319] = gear;
        b
    }

    #[test]
    fn dashboard_reads_only_valid_frames() {
        let mut r = Race::default();
        assert_eq!(r.dashboard(), None);
        let mut b = sample_for_audit(2, 4);
        b[315] = 128;
        b[316] = 255;
        r.accept(&b, Instant::now());
        assert_eq!(r.dashboard(), Some([108, 4, 50, 100]));
        b[0] = 0;
        r.accept(&b, Instant::now());
        assert_eq!(r.dashboard(), None);
    }

    #[test]
    fn validate_frames_and_route_wheels_and_pedals() {
        let now = Instant::now();
        for i in 0..4 {
            let mut r = Race::default();
            r.accept(&sample_for_audit(1, 2), now);
            assert_eq!(r.levels(now), [0.; 6]);
            let mut b = sample_for_audit(17, 2);
            b[196 + 4 * i..200 + 4 * i].copy_from_slice(&0.06f32.to_le_bytes());
            b[84..88].copy_from_slice(&0.9f32.to_le_bytes());
            b[315 + i % 2] = 255;
            r.accept(&b, now);
            let out = r.levels(now);
            assert!(out[i % 2] > 0.9 && out[2 + i % 2] > 0.9 && out[5 - i % 2] > 0.9);
            assert_eq!([out[1 - i % 2], out[3 - i % 2], out[4 + i % 2]], [0.; 3]);
            b[256..260].copy_from_slice(&f32::NAN.to_le_bytes());
            r.accept(&b, now);
            assert!(!r.active());
            assert!(Frame::parse(&b[..323]).is_none());
        }
    }

    #[test]
    fn loopback_expires_repeated_packets_and_releases_port() {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        s.set_nonblocking(true).unwrap();
        let addr = s.local_addr().unwrap();
        let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut r = Race::default();
        let start = Instant::now();
        let mut feed = |bytes: [u8; 324], ms| {
            tx.send_to(&bytes, addr).unwrap();
            let now = start + Duration::from_millis(ms);
            let mut buf = [0; 512];
            for _ in 0..100 {
                if s.peek(&mut buf).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let out = r.poll(&s, &mut buf, now).unwrap();
            (r.active(), out[0])
        };
        assert_eq!(feed(sample_for_audit(u32::MAX - 8, 2), 0), (true, 0.));
        assert!(feed(sample_for_audit(8, 3), 16).1 > 0.);
        assert_eq!(feed(sample_for_audit(5, 4), 100), (true, 0.));
        assert_eq!(feed(sample_for_audit(8, 3), 220), (false, 0.));
        assert_eq!(feed(sample_for_audit(500, 4), 240), (true, 0.));
        assert_eq!(feed([0; 324], 250), (false, 0.));
        drop(s);
        assert!(UdpSocket::bind(addr).is_ok());
    }
}

#[test]
fn typed_north_telemetry_formats_and_sender_epochs_do_not_replay() {
    for (format, len, speed, gear) in [
        (Format::Horizon5Dash324, 324, Some(256), Some(319)),
        (Format::Horizon6Dash324, 324, Some(256), Some(319)),
        (Format::MotorsportDash331, 331, Some(244), Some(307)),
        (Format::MotorsportSled232, 232, None, None),
    ] {
        let mut b = vec![0; len];
        b[0] = 1;
        b[4..8].copy_from_slice(&1u32.to_le_bytes());
        b[8..12].copy_from_slice(&8000f32.to_le_bytes());
        b[12..16].copy_from_slice(&800f32.to_le_bytes());
        b[16..20].copy_from_slice(&2000f32.to_le_bytes());
        b[32..36].copy_from_slice(&30f32.to_le_bytes());
        if let Some(at) = speed {
            b[at..at + 4].copy_from_slice(&30f32.to_le_bytes());
        }
        if let Some(at) = gear {
            b[at] = 2;
        }
        let now = Instant::now();
        let mut r = Race::new(format, 0);
        r.accept(&b, now);
        assert!(r.active(), "{format:?}");
        assert_eq!(r.dashboard().is_some(), gear.is_some());
        r.stop();
        b[4..8].copy_from_slice(&0u32.to_le_bytes());
        r.accept(&b, now + Duration::from_millis(300));
        assert!(!r.active(), "old tick cannot rearm");
    }
    let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
    rx.set_nonblocking(true).unwrap();
    let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
    let wrong = UdpSocket::bind("127.0.0.1:0").unwrap();
    let dest = rx.local_addr().unwrap();
    let mut r = Race::new(Format::Horizon5Dash324, tx.local_addr().unwrap().port());
    let mut buf = [0; 65536];
    let b = tests::sample_for_audit(10, 2);
    wrong.send_to(&b, dest).unwrap();
    let now = Instant::now();
    assert_eq!(r.poll(&rx, &mut buf, now).unwrap(), [0.; 6]);
    tx.send_to(&b, dest).unwrap();
    r.poll(&rx, &mut buf, now + Duration::from_millis(1))
        .unwrap();
    assert!(r.active());
    assert_eq!(r.status(), ("active", 1, 1));
    tx.send_to(&tests::sample_for_audit(11, 3), dest).unwrap();
    assert_eq!(
        r.poll(&rx, &mut buf, now + Duration::from_millis(501))
            .unwrap(),
        [0.; 6]
    );
    assert!(!r.active());
    assert_eq!(r.status(), ("stale", 1, 1));
    tx.send_to(&tests::sample_for_audit(11, 3), dest).unwrap();
    r.poll(&rx, &mut buf, now + Duration::from_millis(502))
        .unwrap();
    assert!(!r.active());
    assert_eq!(r.status(), ("stale", 1, 2));
}
