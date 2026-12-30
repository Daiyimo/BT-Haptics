// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
#![allow(dead_code)]
//! Original BT-Haptics experimental telemetry decoder and grip-only composer.
//! No device I/O. Caller must enforce its existing ownership/start/stop gates.
//! Protocol sources:
//! FH6 https://support.forza.net/hc/en-us/articles/51744149102611-Forza-Horizon-6-Data-Out-Documentation
//! FM2023 https://support.forza.net/hc/en-us/articles/21742934024211-Forza-Motorsport-Data-Out-Documentation
//! FH5 324-byte common offsets: existing BT decoder and https://github.com/bebulli/fh5-telemetry
//! FH5+FH6 have the same length: choose explicitly. FH5 232..244/puddle semantics unverified.
//! Original effect coefficients below are conservative *software candidate* defaults,
//! not vendor presets; they are not a validation of physical strength, latency, or ABS.
use std::net::{SocketAddr, SocketAddrV4};

pub const TTL_MS: u64 = 200;
pub const GRIP_CAP: u8 = 64;
const EVENT_TAIL_MS: u64 = 120;
const MAX_EPOCH_DISCARD: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Horizon5Dash324,
    Horizon6Dash324,
    MotorsportSled232,
    MotorsportDash331,
}
impl Format {
    pub const fn packet_len(self) -> usize {
        match self {
            Self::Horizon5Dash324 | Self::Horizon6Dash324 => 324,
            Self::MotorsportSled232 => 232,
            Self::MotorsportDash331 => 331,
        }
    }
    const fn dash_offset(self) -> Option<usize> {
        match self {
            Self::Horizon5Dash324 | Self::Horizon6Dash324 => Some(244),
            Self::MotorsportDash331 => Some(232),
            Self::MotorsportSled232 => None,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Length,
    RaceFlag,
    NonFinite,
    Range,
    PuddleFlag,
    RumbleFlag,
    Gear,
    WrongSender,
    ClockRegression,
    OldTick,
    RemoteSender,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeedEvidence {
    Reported,
    LocalVelocityNorm,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dash {
    pub accel: u8,
    pub brake: u8,
    pub clutch: u8,
    pub handbrake: u8,
    pub gear: u8,
    pub steer: i8,
}
#[derive(Debug, Clone, PartialEq)]
pub struct DrivingFrame {
    pub tick: u32,
    pub rpm: f32,
    pub max_rpm: f32,
    /// FL, FR, RL, RR. These are estimates derived from public Data Out, never ABS signals.
    pub slip: [f32; 4],
    pub combined_slip: [f32; 4],
    pub suspension_m: [f32; 4],
    pub surface: [f32; 4],
    pub strip: [bool; 4],
    /// FH5 only: None rather than guessing flag/depth semantics.
    pub puddle: Option<[f32; 4]>,
    pub speed_mps: f32,
    pub speed_evidence: SpeedEvidence,
    pub dash: Option<Dash>,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Packet {
    RaceOff { tick: u32 },
    Driving(DrivingFrame),
}

fn u32le(p: &[u8], o: usize) -> u32 {
    // Called only after exact whole datagram length validation.
    u32::from_le_bytes(p[o..o + 4].try_into().expect("known field offset"))
}
fn i32le(p: &[u8], o: usize) -> i32 {
    u32le(p, o) as i32
}
fn f32le(p: &[u8], o: usize, low: f32, high: f32) -> Result<f32, Error> {
    let x = f32::from_bits(u32le(p, o));
    if !x.is_finite() {
        return Err(Error::NonFinite);
    }
    if x < low || x > high {
        return Err(Error::Range);
    }
    Ok(x)
}
fn four(p: &[u8], base: usize, low: f32, high: f32) -> Result<[f32; 4], Error> {
    let mut out = [0.; 4];
    for (i, x) in out.iter_mut().enumerate() {
        *x = f32le(p, base + 4 * i, low, high)?;
    }
    Ok(out)
}
fn flags(p: &[u8], base: usize, err: Error) -> Result<[bool; 4], Error> {
    let mut out = [false; 4];
    for (i, x) in out.iter_mut().enumerate() {
        *x = match i32le(p, base + 4 * i) {
            0 => false,
            1 => true,
            _ => return Err(err),
        };
    }
    Ok(out)
}

/// Exact wire layout, no auto-detection or title guessing.
/// A valid idle packet is allowed to neutralize even if its unused physics fields are garbage.
/// Validate every float consumed by the composer; unused fields are not interpreted.
pub fn decode(format: Format, p: &[u8]) -> Result<Packet, Error> {
    if p.len() != format.packet_len() {
        return Err(Error::Length);
    }
    let tick = u32le(p, 4);
    match i32le(p, 0) {
        0 => return Ok(Packet::RaceOff { tick }),
        1 => {}
        _ => return Err(Error::RaceFlag),
    }
    let max_rpm = f32le(p, 8, 100., 100_000.)?;
    let _idle = f32le(p, 12, 0., max_rpm)?;
    let rpm = f32le(p, 16, 0., max_rpm * 1.5)?;
    let velocity = [
        f32le(p, 32, -1000., 1000.)?,
        f32le(p, 36, -1000., 1000.)?,
        f32le(p, 40, -1000., 1000.)?,
    ];
    // Keep compatible physical ranges with the older FH5 path; bound effects separately.
    let slip = four(p, 84, -1000., 1000.)?;
    let combined_slip = four(p, 180, -1000., 1000.)?;
    let suspension_m = four(p, 196, -3., 3.)?;
    let surface = four(p, 148, -32., 32.)?;
    let strip = flags(p, 116, Error::RumbleFlag)?;
    let puddle = match format {
        Format::Horizon5Dash324 => None, // no reinterpretation of the undocumented FH5 bytes
        Format::Horizon6Dash324 => {
            Some(flags(p, 132, Error::PuddleFlag)?.map(|x| if x { 1. } else { 0. }))
        }
        Format::MotorsportSled232 | Format::MotorsportDash331 => Some(four(p, 132, 0., 16.)?),
    };
    let (speed_mps, speed_evidence, dash) = if let Some(base) = format.dash_offset() {
        // Dash layout position(12), speed(4), power/torque(8), temp(16),
        // boost/fuel/distance(12), lap times(16), lap(2), racePos(1), controls(8).
        let gear = p[base + 75];
        if gear > 16 {
            return Err(Error::Gear);
        }
        let steer = p[base + 76] as i8;
        if steer == i8::MIN {
            return Err(Error::Range);
        }
        let dash = Dash {
            accel: p[base + 71],
            brake: p[base + 72],
            clutch: p[base + 73],
            handbrake: p[base + 74],
            gear,
            steer,
        };
        // FH6's named CarGroup/Smashable fields are not used by current composer.
        // FH5's unknown 12-byte gap, FH6's trailing byte, and unaligned FM tirewear
        // are deliberately not decoded. Do not mistake them for known fields.
        (
            f32le(p, base + 12, 0., 1000.)?,
            SpeedEvidence::Reported,
            Some(dash),
        )
    } else {
        let speed = velocity.iter().map(|v| v * v).sum::<f32>().sqrt();
        (speed, SpeedEvidence::LocalVelocityNorm, None)
    };
    Ok(Packet::Driving(DrivingFrame {
        tick,
        rpm,
        max_rpm,
        slip,
        combined_slip,
        suspension_m,
        surface,
        strip,
        puddle,
        speed_mps,
        speed_evidence,
        dash,
    }))
}

fn forward(last: u32, next: u32) -> bool {
    let d = next.wrapping_sub(last);
    d != 0 && d < 0x8000_0000
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ingest {
    Active,
    Neutral,
}
#[derive(Debug, Clone, Copy, PartialEq)]
struct Peak {
    value: f32,
    at_ms: u64,
}
impl Peak {
    fn level(self, now: u64) -> f32 {
        self.value
            * (1. - (now.saturating_sub(self.at_ms) as f32 / EVENT_TAIL_MS as f32)).clamp(0., 1.)
    }
}
#[derive(Debug)]
pub struct GripTelemetry {
    format: Format,
    sender: SocketAddrV4,
    stopped: bool,
    last_clock: Option<u64>,
    last_tick: Option<u32>,
    active_at: Option<u64>,
    previous: Option<DrivingFrame>,
    bed: [f32; 2],
    peaks: [Peak; 2],
}
impl GripTelemetry {
    /// Caller supplies a pre-authorized exact local sender IP+port. No auto-pair
    /// on first packet, no wildcard. If game restarts/tick resets, explicitly
    /// create a new session rather than rearming the old one.
    pub fn new(format: Format, sender: SocketAddrV4) -> Result<Self, Error> {
        if !sender.ip().is_loopback() {
            return Err(Error::RemoteSender);
        }
        Ok(Self {
            format,
            sender,
            stopped: false,
            last_clock: None,
            last_tick: None,
            active_at: None,
            previous: None,
            bed: [0.; 2],
            peaks: [Peak {
                value: 0.,
                at_ms: 0,
            }; 2],
        })
    }
    pub fn format(&self) -> Format {
        self.format
    }
    pub fn sender(&self) -> SocketAddrV4 {
        self.sender
    }

    fn neutralize(&mut self) {
        self.active_at = None;
        self.previous = None;
        self.bed = [0.; 2];
        self.peaks = [Peak {
            value: 0.,
            at_ms: 0,
        }; 2];
        // Preserve last_tick: stale/invalid input must not make old packets valid.
    }
    /// Explicit stop/revocation; consuming code must close the externally owned
    /// UDP receiver and discard the whole object, not reuse it to re-arm.
    pub fn stop(&mut self) {
        self.stopped = true;
        self.neutralize();
    }
    fn clock(&mut self, now: u64) -> Result<(), Error> {
        if self.last_clock.is_some_and(|old| now < old) {
            self.neutralize();
            return Err(Error::ClockRegression);
        }
        self.last_clock = Some(now);
        if self
            .active_at
            .is_some_and(|at| now.saturating_sub(at) >= TTL_MS)
        {
            self.neutralize();
        }
        Ok(())
    }

    /// UDP worker entry: pass recv_from sender, *entire* datagram, and local
    /// monotonic times derived from Instant. Never use a truncated recv buffer:
    /// worker should use full UDP datagram capacity, then this exact-size check.
    pub fn ingest(
        &mut self,
        sender: SocketAddr,
        bytes: &[u8],
        now_ms: u64,
    ) -> Result<Ingest, Error> {
        if self.stopped {
            return Err(Error::Stopped);
        }
        self.clock(now_ms)?;
        if sender.ip() != std::net::IpAddr::V4(*self.sender.ip()) {
            return Err(Error::WrongSender);
        }
        if self.sender.port() != 0 && sender != SocketAddr::V4(self.sender) {
            return Err(Error::WrongSender);
        }
        match decode(self.format, bytes)? {
            Packet::RaceOff { tick } => {
                if self.sender.port() == 0 {
                    return Err(Error::WrongSender);
                }
                // An off packet from the bound sender always neutralizes; a
                // delayed/duplicate off must not roll back the anti-replay clock.
                if self.last_tick.is_none_or(|last| forward(last, tick)) {
                    self.last_tick = Some(tick);
                }
                self.neutralize();
                Ok(Ingest::Neutral)
            }
            Packet::Driving(frame) => {
                if self.sender.port() == 0 {
                    let SocketAddr::V4(addr) = sender else {
                        return Err(Error::WrongSender);
                    };
                    self.sender = addr;
                }
                let dt_ms = if let Some(last) = self.last_tick {
                    if !forward(last, frame.tick) {
                        return Err(Error::OldTick);
                    }
                    frame.tick.wrapping_sub(last)
                } else {
                    0
                };
                let moving = (frame.speed_mps / 3.).clamp(0., 1.);
                let rev = (frame.rpm / frame.max_rpm).clamp(0., 1.);
                // These are original amplitude-only cues, not commands or
                // physical waveform frequencies. Left/right road & suspension
                // never cross-feed. Gear accent is intentionally bilateral.
                let wheel = [[0, 2], [1, 3]];
                let fresh_delta = self
                    .previous
                    .as_ref()
                    .filter(|_| dt_ms > 0 && dt_ms <= TTL_MS as u32);
                let shift = fresh_delta
                    .and_then(|x| Some((x.dash?.gear, frame.dash?.gear)))
                    .is_some_and(|(old, new)| old > 0 && new > 0 && old != new);
                for (side, [front, rear]) in wheel.into_iter().enumerate() {
                    let road = ((frame.surface[front].abs() + frame.surface[rear].abs()) * 0.5)
                        .clamp(0., 1.);
                    let slip = [front, rear]
                        .into_iter()
                        .map(|i| frame.slip[i].abs().max(frame.combined_slip[i].abs()))
                        .fold(0., f32::max);
                    let slip = ((slip - 0.7) / 1.5).clamp(0., 1.);
                    let strips = if frame.strip[front] || frame.strip[rear] {
                        1.
                    } else {
                        0.
                    };
                    let puddle = frame
                        .puddle
                        .map_or(0., |p| p[front].max(p[rear]).clamp(0., 1.));
                    self.bed[side] = (moving
                        * (0.20 * road + 0.10 * slip + 0.09 * strips + 0.04 * puddle)
                        + 0.08 * rev)
                        .min(0.42);
                    let shock = fresh_delta.map_or(0., |old| {
                        let dt = dt_ms as f32 * 0.001;
                        let rate = (frame.suspension_m[front] - old.suspension_m[front])
                            .abs()
                            .max((frame.suspension_m[rear] - old.suspension_m[rear]).abs())
                            / dt;
                        0.55 * (rate / 4.).clamp(0., 1.) * moving
                    });
                    let candidate = shock.max(if shift { 0.25 } else { 0. });
                    if candidate > 0. && candidate >= self.peaks[side].level(now_ms) {
                        self.peaks[side] = Peak {
                            value: candidate,
                            at_ms: now_ms,
                        };
                    }
                }
                self.last_tick = Some(frame.tick);
                self.active_at = Some(now_ms);
                self.previous = Some(frame);
                Ok(Ingest::Active)
            }
        }
    }
    /// Consumer polls independently even when UDP source stalls. Returns
    /// amplitudes for a *validated* existing physical grip path only.
    pub fn grips(&mut self, now_ms: u64) -> [u8; 2] {
        if self.stopped || self.clock(now_ms).is_err() || self.active_at.is_none() {
            return [0; 2];
        }
        std::array::from_fn(|i| {
            let peak = self.peaks[i].level(now_ms);
            ((self.bed[i] * (1. - 0.35 * peak) + peak).clamp(0., 1.) * GRIP_CAP as f32).round()
                as u8
        })
    }
    /// Fixed BT six-position order SL, SR, GL, GR, TL, TR.
    /// No shoulder/trigger/force output synthesized by this candidate.
    #[cfg(test)]
    pub fn bt_six_u8(&mut self, now_ms: u64) -> [u8; 6] {
        let [l, r] = self.grips(now_ms);
        [0, 0, l, r, 0, 0]
    }
}

impl Format {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "fh5" => Some(Self::Horizon5Dash324),
            "fh6" => Some(Self::Horizon6Dash324),
            "fm-sled" => Some(Self::MotorsportSled232),
            "fm-dash" => Some(Self::MotorsportDash331),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Horizon5Dash324 => "fh5",
            Self::Horizon6Dash324 => "fh6",
            Self::MotorsportSled232 => "fm-sled",
            Self::MotorsportDash331 => "fm-dash",
        }
    }
}
pub(super) struct Reading {
    pub levels: [u8; 2],
    pub fresh: bool,
    pub lost: bool,
    pub phase: &'static str,
    pub accepted: u64,
    pub rejected: u64,
}
pub(super) struct Receiver {
    socket: std::net::UdpSocket,
    format: Format,
    sender_port: u16,
    route: Option<GripTelemetry>,
    start: std::time::Instant,
    last_poll: std::time::Instant,
    terminal: bool,
    buffer: Box<[u8; 65536]>,
    active: bool,
    seen: bool,
    accepted: u64,
    rejected: u64,
}
impl Receiver {
    pub fn bind(format: Format, port: u16, sender_port: u16) -> std::io::Result<Self> {
        if port < 1024 || (format == Format::Horizon6Dash324 && (5200..=5300).contains(&port)) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "telemetry port",
            ));
        }
        let socket = std::net::UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, port))?;
        socket.set_nonblocking(true)?;
        let now = std::time::Instant::now();
        Ok(Self {
            socket,
            format,
            sender_port,
            route: None,
            start: now,
            last_poll: now,
            terminal: false,
            buffer: Box::new([0; 65536]),
            active: false,
            seen: false,
            accepted: 0,
            rejected: 0,
        })
    }
    fn terminal_error(&mut self) -> std::io::Error {
        self.terminal = true;
        self.active = false;
        if let Some(route) = self.route.as_mut() {
            route.stop();
        }
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "telemetry epoch closed; stop rather than replay",
        )
    }
    /// After a settings/owner boundary or host scheduling stall, drop all queued
    /// datagrams. A bounded drain must prove an empty socket before resuming.
    /// Preserve the sender/tick high-water mark on the already pinned route.
    /// The protocol provides no authenticated source timestamp or receive age;
    /// a datagram arriving *after* this queue boundary is still just new local
    /// receipt, not proof of its absolute age at the game.
    fn clear_at(&mut self, now: std::time::Instant) -> std::io::Result<()> {
        if self.terminal || now < self.last_poll {
            return Err(self.terminal_error());
        }
        self.last_poll = now;
        self.active = false;
        if let Some(route) = self.route.as_mut() {
            route.neutralize();
        }
        for _ in 0..MAX_EPOCH_DISCARD {
            match self.socket.recv_from(&mut self.buffer[..]) {
                Ok((n, sender)) => {
                    self.rejected = self.rejected.saturating_add(1);
                    if let Some(route) = self.route.as_mut()
                        && sender == SocketAddr::V4(route.sender())
                        && let Ok(packet) = decode(self.format, &self.buffer[..n])
                    {
                        let tick = match packet {
                            Packet::RaceOff { tick } => tick,
                            Packet::Driving(frame) => frame.tick,
                        };
                        if route.last_tick.is_none_or(|last| forward(last, tick)) {
                            route.last_tick = Some(tick);
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => {
                    self.terminal_error();
                    return Err(e);
                }
            }
        }
        match self.socket.peek_from(&mut self.buffer[..]) {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(()),
            Err(e) => {
                self.terminal_error();
                Err(e)
            }
            Ok(_) => Err(self.terminal_error()),
        }
    }
    pub fn clear(&mut self) -> std::io::Result<()> {
        self.clear_at(std::time::Instant::now())
    }
    /// Recheck local receipt freshness after any blocking physical identity
    /// verification. This is not an authenticated game send timestamp.
    pub fn fresh_at(&self, now: std::time::Instant) -> bool {
        if self.terminal || !self.active || now < self.last_poll {
            return false;
        }
        let ms = now
            .saturating_duration_since(self.start)
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        self.route
            .as_ref()
            .and_then(|r| r.active_at)
            .is_some_and(|at| ms.saturating_sub(at) < TTL_MS)
    }
    pub fn poll(&mut self, now: std::time::Instant) -> std::io::Result<Reading> {
        if self.terminal || now < self.last_poll {
            return Err(self.terminal_error());
        }
        if now.duration_since(self.last_poll) >= std::time::Duration::from_millis(TTL_MS) {
            self.clear_at(now)?;
            return Ok(Reading {
                levels: [0; 2],
                fresh: false,
                lost: true,
                phase: "stale",
                accepted: self.accepted,
                rejected: self.rejected,
            });
        }
        self.last_poll = now;
        let ms = now
            .saturating_duration_since(self.start)
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        let mut fresh = false;
        let mut off = false;
        let mut count = 0;
        for _ in 0..16 {
            match self.socket.recv_from(&mut self.buffer[..]) {
                Ok((n, SocketAddr::V4(sender))) => {
                    count += 1;
                    if *sender.ip() != std::net::Ipv4Addr::LOCALHOST
                        || (self.sender_port != 0 && sender.port() != self.sender_port)
                    {
                        self.rejected += 1;
                        continue;
                    }
                    if self.route.is_none() {
                        // Explicitly selected format and local-only policy. Only the first
                        // valid driving packet can pin a sender. This is not process auth.
                        if !matches!(
                            decode(self.format, &self.buffer[..n]),
                            Ok(Packet::Driving(_))
                        ) {
                            self.rejected += 1;
                            continue;
                        }
                        self.route = GripTelemetry::new(self.format, sender).ok();
                    }
                    match self.route.as_mut().unwrap().ingest(
                        SocketAddr::V4(sender),
                        &self.buffer[..n],
                        ms,
                    ) {
                        Ok(Ingest::Active) => {
                            self.accepted += 1;
                            self.seen = true;
                            fresh = true;
                        }
                        Ok(Ingest::Neutral) => {
                            self.accepted += 1;
                            fresh = true;
                            off = true;
                        }
                        Err(_) => self.rejected += 1,
                    }
                }
                Ok((_n, _)) => {
                    count += 1;
                    self.rejected += 1;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        if count == 16 {
            match self.socket.peek_from(&mut self.buffer[..]) {
                Ok(_) => {
                    return Err(self.terminal_error());
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
        }
        // If a race-off is present in the current batch, clear this update even if
        // a subsequent on packet also arrived. A later fresh packet may rearm on
        // the same pinned sender, via the output zero barrier.
        if off && let Some(r) = self.route.as_mut() {
            r.neutralize();
        }
        let levels = self.route.as_mut().map_or([0; 2], |r| r.grips(ms));
        let active = self.route.as_ref().is_some_and(|r| r.active_at.is_some());
        let lost = (self.active && !active) || off;
        self.active = active;
        let phase = if active {
            "active"
        } else if off {
            "race-off"
        } else if self.seen {
            "stale"
        } else {
            "waiting"
        };
        Ok(Reading {
            levels,
            fresh,
            lost,
            phase,
            accepted: self.accepted,
            rejected: self.rejected,
        })
    }
}
impl Drop for Receiver {
    fn drop(&mut self) {
        if let Some(r) = self.route.as_mut() {
            r.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, SocketAddrV4};
    fn endpoint(port: u16) -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)
    }
    fn wi(p: &mut [u8], o: usize, x: u32) {
        p[o..o + 4].copy_from_slice(&x.to_le_bytes());
    }
    fn wf(p: &mut [u8], o: usize, x: f32) {
        wi(p, o, x.to_bits());
    }
    fn sample(fmt: Format, tick: u32, gear: u8) -> Vec<u8> {
        let mut p = vec![0; fmt.packet_len()];
        wi(&mut p, 0, 1);
        wi(&mut p, 4, tick);
        wf(&mut p, 8, 8000.);
        wf(&mut p, 12, 1000.);
        wf(&mut p, 16, 4000.);
        wf(&mut p, 40, 20.);
        if let Some(base) = fmt.dash_offset() {
            wf(&mut p, base + 12, 20.);
            p[base + 71] = 77;
            p[base + 72] = 31;
            p[base + 73] = 4;
            p[base + 74] = 9;
            p[base + 75] = gear;
            p[base + 76] = (-41i8) as u8;
        }
        p
    }
    fn drive(fmt: Format, p: &[u8]) -> DrivingFrame {
        match decode(fmt, p).unwrap() {
            Packet::Driving(f) => f,
            _ => panic!("not racing"),
        }
    }
    #[test]
    fn layouts_are_explicit_and_offsets_are_not_inferred() {
        let h5 = Format::Horizon5Dash324;
        let h6 = Format::Horizon6Dash324;
        let sled = Format::MotorsportSled232;
        let fm = Format::MotorsportDash331;
        let mut p = sample(h5, 3, 4);
        p[232..244].fill(0xff); // ignored FH5 gap
        wi(&mut p, 132, 0xffffffff); // FH5 puddle type not assumed
        p[323] = 0xa5;
        let d = drive(h5, &p);
        assert_eq!(d.tick, 3);
        assert_eq!(d.puddle, None);
        assert_eq!(
            d.dash.unwrap(),
            Dash {
                accel: 77,
                brake: 31,
                clutch: 4,
                handbrake: 9,
                gear: 4,
                steer: -41
            }
        );
        assert_eq!(decode(h6, &p), Err(Error::PuddleFlag)); // 324 is not proof of version
        let mut p = sample(h6, 4, 5);
        wi(&mut p, 132, 1);
        assert_eq!(drive(h6, &p).puddle, Some([1., 0., 0., 0.]));
        assert_eq!(decode(sled, &p), Err(Error::Length));
        let mut q = sample(fm, 5, 6);
        wf(&mut q, 132, 0.25);
        // Deliberately nonzero unaligned FM tail; unused by grip composer.
        wf(&mut q, 311, 0.7);
        wi(&mut q, 327, 24);
        let d = drive(fm, &q);
        assert_eq!(d.dash.unwrap().gear, 6);
        assert_eq!(d.puddle, Some([0.25, 0., 0., 0.]));
        let d = drive(sled, &sample(sled, 6, 8));
        assert_eq!(d.dash, None);
        assert_eq!(d.speed_evidence, SpeedEvidence::LocalVelocityNorm);
        assert_eq!(d.speed_mps, 20.);
    }
    #[test]
    fn invalid_samples_and_idle_are_clear() {
        let f = Format::Horizon6Dash324;
        let mut p = sample(f, 8, 2);
        wf(&mut p, 148, f32::NAN);
        assert_eq!(decode(f, &p), Err(Error::NonFinite));
        wf(&mut p, 148, 0.);
        wf(&mut p, 196, 4.);
        assert_eq!(decode(f, &p), Err(Error::Range));
        wf(&mut p, 196, 0.);
        wi(&mut p, 116, 2);
        assert_eq!(decode(f, &p), Err(Error::RumbleFlag));
        wi(&mut p, 116, 0);
        p[319] = 255;
        assert_eq!(decode(f, &p), Err(Error::Gear));
        wi(&mut p, 0, 2);
        assert_eq!(decode(f, &p), Err(Error::RaceFlag));
        wi(&mut p, 0, 0);
        assert_eq!(decode(f, &p), Ok(Packet::RaceOff { tick: 8 }));
        assert_eq!(decode(f, &p[..323]), Err(Error::Length));
        p.push(0);
        assert_eq!(decode(f, &p), Err(Error::Length));
    }
    #[test]
    fn explicit_sender_tick_wrap_and_timeout_do_not_rearm_old_packets() {
        let f = Format::Horizon5Dash324;
        let ep = endpoint(5307);
        let mut wildcard = GripTelemetry::new(f, endpoint(0)).unwrap();
        let first = sample(f, 7, 2);
        assert_eq!(wildcard.ingest(ep.into(), &first, 10), Ok(Ingest::Active));
        assert_eq!(wildcard.sender(), ep);
        assert_eq!(
            wildcard.ingest(endpoint(5308).into(), &first, 20),
            Err(Error::WrongSender)
        );
        let mut s = GripTelemetry::new(f, ep).unwrap();
        let mut p = sample(f, u32::MAX, 2);
        assert_eq!(s.ingest(ep.into(), &p, 10), Ok(Ingest::Active));
        assert!(s.grips(10).iter().all(|x| *x > 0));
        wi(&mut p, 4, 0);
        assert_eq!(s.ingest(ep.into(), &p, 20), Ok(Ingest::Active));
        assert_eq!(s.ingest(ep.into(), &p, 30), Err(Error::OldTick));
        wi(&mut p, 4, 1);
        assert_eq!(
            s.ingest(endpoint(5308).into(), &p, 100),
            Err(Error::WrongSender)
        );
        assert_ne!(s.grips(219), [0, 0]);
        assert_eq!(s.grips(220), [0, 0]);
        wi(&mut p, 4, u32::MAX);
        assert_eq!(s.ingest(ep.into(), &p, 221), Err(Error::OldTick));
        wi(&mut p, 4, 1);
        assert_eq!(s.ingest(ep.into(), &p, 222), Ok(Ingest::Active));
        wi(&mut p, 0, 0);
        wi(&mut p, 4, 0);
        assert_eq!(s.ingest(ep.into(), &p, 223), Ok(Ingest::Neutral));
        assert_eq!(s.grips(223), [0, 0]);
        wi(&mut p, 0, 1);
        assert_eq!(s.ingest(ep.into(), &p, 224), Err(Error::OldTick));
        wi(&mut p, 4, 2);
        assert_eq!(s.ingest(ep.into(), &p, 225), Ok(Ingest::Active));
        assert_eq!(s.grips(224), [0, 0]); // local monotonic clock regression neutralizes
    }
    #[test]
    fn left_and_right_road_shock_and_bilateral_shift_are_amp_bounded() {
        let f = Format::MotorsportDash331;
        let ep = endpoint(5309);
        let mut s = GripTelemetry::new(f, ep).unwrap();
        let mut p = sample(f, 10, 2);
        wf(&mut p, 148, 1.);
        wf(&mut p, 156, 1.); // left road only
        s.ingest(ep.into(), &p, 10).unwrap();
        let a = s.grips(10);
        assert!(a[0] > a[1]);
        let mut p = sample(f, 30, 2);
        wf(&mut p, 200, 0.2);
        wf(&mut p, 208, 0.2); // right suspension
        s.ingest(ep.into(), &p, 30).unwrap();
        let a = s.grips(30);
        assert!(a[1] > a[0]);
        assert!(a.iter().all(|x| *x <= GRIP_CAP));
        let b = s.grips(150);
        assert!(b[1] < a[1]); // transient decays without resend
        let p = sample(f, 160, 3);
        s.ingest(ep.into(), &p, 160).unwrap();
        let a = s.grips(160);
        assert!(a[0] > 0 && a[0] == a[1]);
        assert_eq!(s.bt_six_u8(160), [0, 0, a[0], a[1], 0, 0]);
        s.stop();
        assert_eq!(s.grips(161), [0, 0]);
        assert_eq!(
            s.ingest(ep.into(), &sample(f, 180, 4), 180),
            Err(Error::Stopped)
        );
    }
    #[test]
    fn sled_has_no_inferred_pedal_or_shift_outputs() {
        let f = Format::MotorsportSled232;
        let ep = endpoint(5310);
        let mut s = GripTelemetry::new(f, ep).unwrap();
        s.ingest(ep.into(), &sample(f, 10, 1), 10).unwrap();
        let a = s.bt_six_u8(10);
        s.ingest(ep.into(), &sample(f, 20, 7), 20).unwrap();
        assert_eq!(a, s.bt_six_u8(20));
        assert_eq!(a[4..6], [0, 0]);
    }
    #[test]
    fn invalid_numeric_packet_never_renews_ttl() {
        let f = Format::Horizon6Dash324;
        let ep = endpoint(5311);
        let mut s = GripTelemetry::new(f, ep).unwrap();
        s.ingest(ep.into(), &sample(f, 10, 1), 10).unwrap();
        let mut p = sample(f, 20, 2);
        wf(&mut p, 256, f32::INFINITY);
        assert_eq!(s.ingest(ep.into(), &p, 190), Err(Error::NonFinite));
        assert_eq!(s.grips(210), [0, 0]);
    }

    #[test]
    fn independent_literal_offset_sentinels() {
        // Build fields at the documented offsets without consulting
        // Format::dash_offset or sample(). This catches mirrored fixture bugs.
        for (fmt, length, speed_o, accel_o, gear_o, steer_o) in [
            (
                Format::Horizon5Dash324,
                324usize,
                256usize,
                315usize,
                319usize,
                320usize,
            ),
            (Format::Horizon6Dash324, 324, 256, 315, 319, 320),
            (Format::MotorsportDash331, 331, 244, 303, 307, 308),
        ] {
            let mut p = vec![0; length];
            wi(&mut p, 0, 1);
            wi(&mut p, 4, 0x1234_5678);
            wf(&mut p, 8, 9000.);
            wf(&mut p, 12, 800.);
            wf(&mut p, 16, 3500.);
            wf(&mut p, 84, 0.7);
            wf(&mut p, 88, 0.1);
            wf(&mut p, 180, 0.4);
            wf(&mut p, 184, 0.2);
            wf(&mut p, 196, 0.03);
            wf(&mut p, 200, 0.07);
            wf(&mut p, 148, 0.8);
            wf(&mut p, 152, 0.2);
            wi(&mut p, 124, 1); // RL
            wf(&mut p, speed_o, 55.);
            p[accel_o..accel_o + 4].copy_from_slice(&[222, 11, 99, 17]);
            p[gear_o] = 7;
            p[steer_o] = (-113i8) as u8;
            let d = drive(fmt, &p);
            assert_eq!(d.tick, 0x1234_5678);
            assert_eq!(d.speed_mps, 55.);
            assert_eq!(d.slip, [0.7, 0.1, 0., 0.]);
            assert_eq!(d.combined_slip, [0.4, 0.2, 0., 0.]);
            assert_eq!(d.suspension_m, [0.03, 0.07, 0., 0.]);
            assert_eq!(d.surface, [0.8, 0.2, 0., 0.]);
            assert_eq!(d.strip, [false, false, true, false]);
            assert_eq!(
                d.dash.unwrap(),
                Dash {
                    accel: 222,
                    brake: 11,
                    clutch: 99,
                    handbrake: 17,
                    gear: 7,
                    steer: -113
                }
            );
        }
        let mut p = vec![0; 232];
        wi(&mut p, 0, 1);
        wi(&mut p, 4, 9);
        wf(&mut p, 8, 7000.);
        wf(&mut p, 12, 800.);
        wf(&mut p, 16, 3200.);
        wf(&mut p, 32, 3.);
        wf(&mut p, 40, 4.);
        let d = drive(Format::MotorsportSled232, &p);
        assert_eq!(d.speed_mps, 5.);
        assert!(d.dash.is_none());
    }
    #[test]
    fn actual_loopback_udp_pins_first_valid_sender_and_neutralizes() {
        use std::net::UdpSocket;
        use std::time::{Duration, Instant};
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        let second = UdpSocket::bind("127.0.0.1:0").unwrap();
        // Bind via OS-selected port in fixture while preserving production port guard.
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.set_nonblocking(true).unwrap();
        let address = socket.local_addr().unwrap();
        let mut r = Receiver {
            socket,
            format: Format::Horizon5Dash324,
            sender_port: 0,
            route: None,
            start: Instant::now(),
            last_poll: Instant::now(),
            terminal: false,
            buffer: Box::new([0; 65536]),
            active: false,
            seen: false,
            accepted: 0,
            rejected: 0,
        };
        let mut datagram = vec![0u8; 324];
        datagram[..4].copy_from_slice(&1u32.to_le_bytes());
        datagram[4..8].copy_from_slice(&100u32.to_le_bytes());
        datagram[8..12].copy_from_slice(&8000f32.to_le_bytes());
        datagram[12..16].copy_from_slice(&1000f32.to_le_bytes());
        datagram[16..20].copy_from_slice(&4000f32.to_le_bytes());
        datagram[256..260].copy_from_slice(&20f32.to_le_bytes());
        datagram[148..152].copy_from_slice(&1f32.to_le_bytes());
        datagram[319] = 3;
        sender.send_to(&datagram, address).unwrap();
        let first = r.poll(Instant::now()).unwrap();
        assert!(first.fresh && first.levels[0] > first.levels[1]);
        datagram[4..8].copy_from_slice(&101u32.to_le_bytes());
        second.send_to(&datagram, address).unwrap();
        let rejected = r.poll(Instant::now()).unwrap();
        assert!(!rejected.fresh && rejected.rejected == 1);
        let mut off = datagram.clone();
        off[..4].copy_from_slice(&0u32.to_le_bytes());
        sender.send_to(&off, address).unwrap();
        let stopped = r.poll(Instant::now()).unwrap();
        assert!(stopped.lost && stopped.levels == [0, 0]);
        datagram[4..8].copy_from_slice(&102u32.to_le_bytes());
        sender.send_to(&datagram, address).unwrap();
        assert!(r.poll(Instant::now()).unwrap().fresh);
        let stale = r.poll(Instant::now() + Duration::from_millis(205)).unwrap();
        assert!(stale.lost && stale.levels == [0, 0] && !stale.fresh);
    }

    fn local_receiver() -> (Receiver, std::net::UdpSocket, SocketAddr) {
        let sender = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.set_nonblocking(true).unwrap();
        let address = socket.local_addr().unwrap();
        let now = std::time::Instant::now();
        let r = Receiver {
            socket,
            format: Format::Horizon5Dash324,
            sender_port: 0,
            route: None,
            start: now,
            last_poll: now,
            terminal: false,
            buffer: Box::new([0; 65536]),
            active: false,
            seen: false,
            accepted: 0,
            rejected: 0,
        };
        (r, sender, address)
    }
    #[test]
    fn queued_packet_after_500ms_stall_never_rearms_until_new_boundary() {
        let (mut r, sender, addr) = local_receiver();
        let epoch = r.last_poll;
        let send = |tick| {
            sender
                .send_to(&sample(Format::Horizon5Dash324, tick, 2), addr)
                .unwrap()
        };
        send(100);
        assert!(r.poll(epoch).unwrap().fresh);
        assert!(r.fresh_at(epoch + std::time::Duration::from_millis(199)));
        assert!(!r.fresh_at(epoch + std::time::Duration::from_millis(200)));
        send(116);
        send(132);
        let stalled = r
            .poll(epoch + std::time::Duration::from_millis(500))
            .unwrap();
        assert_eq!(stalled.levels, [0, 0]);
        assert!(!stalled.fresh && stalled.lost);
        send(132); // buffered tick was observed but not played.
        assert!(
            !r.poll(epoch + std::time::Duration::from_millis(510))
                .unwrap()
                .fresh
        );
        send(148);
        assert!(
            r.poll(epoch + std::time::Duration::from_millis(520))
                .unwrap()
                .fresh
        );
    }
    #[test]
    fn config_clear_discards_buffer_and_preserves_sender() {
        let (mut r, sender, addr) = local_receiver();
        let send = |tick| {
            sender
                .send_to(&sample(Format::Horizon5Dash324, tick, 2), addr)
                .unwrap()
        };
        send(100);
        assert!(r.poll(std::time::Instant::now()).unwrap().fresh);
        send(116);
        r.clear().unwrap();
        let quiet = r.poll(std::time::Instant::now()).unwrap();
        assert_eq!(quiet.levels, [0, 0]);
        assert!(!quiet.fresh);
        send(116);
        assert!(!r.poll(std::time::Instant::now()).unwrap().fresh);
        let other = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        other
            .send_to(&sample(Format::Horizon5Dash324, 999, 2), addr)
            .unwrap();
        assert!(!r.poll(std::time::Instant::now()).unwrap().fresh);
        send(132);
        assert!(r.poll(std::time::Instant::now()).unwrap().fresh);
    }
    #[test]
    fn startup_purge_never_anchors_old_sender() {
        let (mut r, sender, addr) = local_receiver();
        sender
            .send_to(&sample(Format::Horizon5Dash324, 100, 2), addr)
            .unwrap();
        r.clear().unwrap();
        assert!(r.route.is_none());
        assert!(!r.poll(std::time::Instant::now()).unwrap().fresh);
        let other = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        other
            .send_to(&sample(Format::Horizon5Dash324, 200, 2), addr)
            .unwrap();
        assert!(r.poll(std::time::Instant::now()).unwrap().fresh);
        assert_eq!(
            SocketAddr::V4(r.route.as_ref().unwrap().sender()),
            other.local_addr().unwrap()
        );
    }
    #[test]
    fn flood_closes_epoch_no_retry() {
        let (mut r, sender, addr) = local_receiver();
        // Small malformed datagrams fit within normal socket buffers.
        for _ in 0..(MAX_EPOCH_DISCARD + 8) {
            sender.send_to(&[1], addr).unwrap();
        }
        assert!(r.clear().is_err());
        assert!(r.terminal);
        assert!(r.poll(std::time::Instant::now()).is_err());
    }
}
