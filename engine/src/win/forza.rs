// SPDX-License-Identifier: GPL-3.0-only
//! Forza Horizon 5 Data Out, 324-byte little-endian Dash layout.
//! The Horizon extension shifts the dashboard fields 12 bytes past Motorsport's.
use std::{
    io,
    net::UdpSocket,
    time::{Duration, Instant},
};

const EXPIRY: Duration = Duration::from_millis(200);

#[derive(Clone, Copy)]
struct Frame {
    tick: u32,
    gear: u8,
    suspension: [f32; 4],
    slip: [f32; 4],
    speed: f32,
    throttle: f32,
    brake: f32,
}

impl Frame {
    fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 324 {
            return None;
        }
        let word = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        let float = |i| f32::from_bits(word(i));
        let frame = Self {
            tick: word(4),
            gear: bytes[319],
            suspension: std::array::from_fn(|i| float(196 + i * 4)),
            slip: std::array::from_fn(|i| float(84 + i * 4)),
            speed: float(256),
            throttle: f32::from(bytes[315]) / 255.,
            brake: f32::from(bytes[316]) / 255.,
        };
        (word(0) == 1
            && (0.0..=250.).contains(&frame.speed)
            && frame.gear <= 12
            && frame.suspension.iter().all(|x| x.abs() <= 3.)
            && frame.slip.iter().all(|x| x.abs() <= 1000.))
        .then_some(frame)
    }
}

#[derive(Default)]
pub(super) struct Race {
    last: Option<(Frame, Instant)>,
    last_tick: Option<u32>,
    shift: Option<Instant>,
    impacts: [Option<(Instant, f32)>; 2],
}

impl Race {
    pub fn active(&self) -> bool {
        self.last.is_some()
    }

    // Dashboard only. The haptic path continues to use the original floats.
    pub(super) fn dashboard(&self) -> Option<[u16; 4]> {
        let (frame, _) = self.last?;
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
        let Some(current) = Frame::parse(bytes) else {
            self.stop();
            return;
        };
        // Only forward game ticks can renew a live signal. Allow a new race clock after expiry.
        if let Some(tick) = self.last_tick {
            let delta = current.tick.wrapping_sub(tick);
            if delta == 0 || (self.active() && delta > i32::MAX as u32) {
                return;
            }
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
    }

    pub fn poll(
        &mut self,
        socket: &UdpSocket,
        buffer: &mut [u8],
        now: Instant,
    ) -> io::Result<[f32; 6]> {
        if self
            .last
            .is_some_and(|(_, t)| now.duration_since(t) >= EXPIRY)
        {
            self.stop();
        }
        for _ in 0..16 {
            match socket.recv(buffer) {
                Ok(n) => self.accept(&buffer[..n], now),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(tick: u32, gear: u8) -> [u8; 324] {
        let mut b = [0; 324];
        b[0] = 1;
        b[4..8].copy_from_slice(&tick.to_le_bytes());
        b[256..260].copy_from_slice(&30f32.to_le_bytes());
        b[319] = gear;
        b
    }

    #[test]
    fn dashboard_reads_only_valid_frames() {
        let mut r = Race::default();
        assert_eq!(r.dashboard(), None);
        let mut b = sample(2, 4);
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
            r.accept(&sample(1, 2), now);
            assert_eq!(r.levels(now), [0.; 6]);
            let mut b = sample(17, 2);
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
        assert_eq!(feed(sample(u32::MAX - 8, 2), 0), (true, 0.));
        assert!(feed(sample(8, 3), 16).1 > 0.);
        assert_eq!(feed(sample(5, 4), 100), (true, 0.));
        assert_eq!(feed(sample(8, 3), 220), (false, 0.));
        assert_eq!(feed(sample(500, 4), 240), (true, 0.));
        assert_eq!(feed([0; 324], 250), (false, 0.));
        drop(s);
        assert!(UdpSocket::bind(addr).is_ok());
    }
}
