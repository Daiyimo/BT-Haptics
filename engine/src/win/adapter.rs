// SPDX-License-Identifier: GPL-3.0-only
//! Opt-in loopback input. No network discovery, injection or device access.
use super::rhythm_worker::Pipeline;
use crate::protocol::Settings;
use std::{
    net::UdpSocket,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Default)]
pub(super) struct Adapter {
    enabled: bool,
    socket: Option<UdpSocket>,
    retry_at: Option<Instant>,
    last: Option<(Instant, u32)>,
    pub(super) native: Option<[f32; 6]>,
    pub(super) pcm: Option<Pipeline>,
}

impl Adapter {
    pub(super) fn fresh(&self, now: Instant) -> bool {
        self.last
            .and_then(|(at, _)| now.checked_duration_since(at))
            .is_some_and(|d| d < Duration::from_millis(100))
    }
    pub(super) fn source(&self) -> u8 {
        if !self.enabled {
            0
        } else if self.socket.is_none() {
            4
        } else if self.native.is_some() {
            3
        } else if self.pcm.is_some() {
            2
        } else {
            1
        }
    }
    fn clear(&mut self) {
        self.native = None;
        self.pcm = None;
        self.last = None;
    }
    fn ensure_bound(&mut self, now: Instant, port: u16) {
        self.enabled = true;
        if self.socket.is_some() || self.retry_at.is_some_and(|deadline| now < deadline) {
            return;
        }
        self.socket = UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, port))
            .and_then(|s| {
                s.set_nonblocking(true)?;
                Ok(s)
            })
            .ok();
        self.retry_at = self.socket.is_none().then(|| now + Duration::from_secs(1));
    }

    pub(super) fn poll(&mut self, now: Instant, settings: &Settings, adaptive: bool, gain: f32) {
        if !settings.sound.adapter {
            if self.enabled {
                *self = Self::default();
            }
            return;
        }
        self.ensure_bound(now, 5301);
        if self
            .last
            .is_some_and(|(t, _)| now.duration_since(t) >= Duration::from_millis(100))
        {
            self.clear();
        }
        if let Some(dsp) = &mut self.pcm {
            dsp.configure(settings);
        }
        let Some(socket) = &self.socket else { return };
        let clock = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let mut packet = [0; 978];
        let mut invalid = false;
        for _ in 0..8 {
            let Ok(n) = socket.recv(&mut packet) else {
                break;
            };
            if !matches!(n, 23 | 977) || &packet[..4] != b"BTH1" {
                invalid = true;
                continue;
            }
            let seq = u32::from_le_bytes(packet[4..8].try_into().unwrap());
            let stamp = u64::from_le_bytes(packet[8..16].try_into().unwrap());
            if clock.abs_diff(stamp) >= 100 {
                invalid = true;
                continue;
            }
            let native = packet[16] == 1 && n == 23;
            let audio = packet[16] == 2 && n == 977;
            if !native && (!audio || self.native.is_some()) {
                if !audio {
                    invalid = true;
                }
                continue;
            }
            if native == self.native.is_some()
                && self
                    .last
                    .is_some_and(|(_, s)| seq.wrapping_sub(s) as i32 <= 0)
            {
                continue;
            }
            self.last = Some((
                now - Duration::from_millis(clock.saturating_sub(stamp)),
                seq,
            ));
            if native {
                self.pcm = None;
                self.native = Some(std::array::from_fn(|i| f32::from(packet[17 + i]) / 255.));
            } else {
                let dsp = self.pcm.get_or_insert_with(|| {
                    let mut p = Pipeline::new(48000, adaptive, true);
                    p.configure(settings);
                    p
                });
                for x in packet[17..n].as_chunks::<4>().0 {
                    dsp.push(
                        [0, 2].map(|i| f32::from(i16::from_le_bytes([x[i], x[i + 1]])) / 32768.),
                        gain,
                    );
                }
            }
        }
        if invalid {
            self.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retries_busy_port_after_backoff() {
        let busy = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = busy.local_addr().unwrap().port();
        let now = Instant::now();
        let mut input = Adapter::default();
        input.ensure_bound(now, port);
        assert_eq!(input.source(), 4);
        drop(busy);
        input.ensure_bound(now + Duration::from_millis(999), port);
        assert_eq!(input.source(), 4);
        input.ensure_bound(now + Duration::from_secs(1), port);
        assert_eq!(input.source(), 1);
    }

    #[test]
    fn loopback_priority_sequence_and_expiry() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_nonblocking(true).unwrap();
        let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
        tx.connect(rx.local_addr().unwrap()).unwrap();
        let mut input = Adapter {
            enabled: true,
            socket: Some(rx),
            ..Default::default()
        };
        let mut s = Settings::default();
        s.sound.adapter = true;
        let now = Instant::now();
        let mut packet = [0; 977];
        packet[..4].copy_from_slice(b"BTH1");
        packet[8..16].copy_from_slice(
            &(SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64)
                .to_le_bytes(),
        );
        packet[16] = 2;
        tx.send(&packet).unwrap();
        input.poll(now, &s, true, 1.);
        assert_eq!(input.source(), 2);
        packet[16] = 1;
        packet[17] = 255;
        tx.send(&packet[..23]).unwrap();
        packet[17] = 0;
        tx.send(&packet[..23]).unwrap();
        packet[16] = 2;
        tx.send(&packet).unwrap();
        input.poll(now, &s, true, 1.);
        assert_eq!(input.native, Some([1., 0., 0., 0., 0., 0.]));
        input.poll(now + Duration::from_millis(101), &s, true, 1.);
        assert_eq!(input.source(), 1);
        s.sound.adapter = false;
        input.poll(now, &s, true, 1.);
        assert_eq!(input.source(), 0);
    }

    #[test]
    fn invalid_packet_clears_previous_native_and_never_creates_default_output() {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_nonblocking(true).unwrap();
        let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
        tx.connect(rx.local_addr().unwrap()).unwrap();
        let mut input = Adapter {
            enabled: true,
            socket: Some(rx),
            ..Default::default()
        };
        let mut s = Settings::default();
        s.sound.adapter = true;
        let now = Instant::now();
        let mut packet = [0u8; 23];
        packet[..4].copy_from_slice(b"BTH1");
        packet[8..16].copy_from_slice(
            &(SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64)
                .to_le_bytes(),
        );
        packet[16] = 1;
        packet[17] = 255;
        tx.send(&packet).unwrap();
        input.poll(now, &s, false, 1.);
        assert!(input.native.is_some());
        tx.send(b"bad").unwrap();
        input.poll(now + Duration::from_millis(1), &s, false, 1.);
        assert!(input.native.is_none());
        assert!(input.pcm.is_none());
        assert_eq!(input.source(), 1, "bound socket, waiting without fallback");
        let mut idle = Adapter::default();
        idle.poll(now, &s, false, 1.);
        assert!(idle.native.is_none() && idle.pcm.is_none());
        assert!(matches!(idle.source(), 1 | 4));
    }
}
