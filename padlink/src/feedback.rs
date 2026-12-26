// SPDX-License-Identifier: GPL-3.0-only
//! ASB14 feedback. Each HID update renews only the fields it carries.
use std::{
    io::{self, Write},
    time::{Duration, Instant},
};

fn word(p: &[u8]) -> u16 {
    u16::from_le_bytes([p[0], p[1]])
}
fn dword(p: &[u8]) -> u32 {
    u32::from_le_bytes(p[..4].try_into().unwrap())
}

#[derive(Default, Clone, Copy)]
struct Sample {
    pair: [u16; 2],
    at: Option<Instant>,
}
impl Sample {
    fn new(pair: [u16; 2], now: Instant) -> Self {
        Self {
            pair,
            at: Some(now),
        }
    }
    fn read(self, now: Instant) -> Option<[u16; 2]> {
        (now.checked_duration_since(self.at?)? < Duration::from_millis(120)).then_some(self.pair)
    }
}

#[derive(PartialEq, Default)]
struct Effect {
    command: [u8; 4],
    curve: Option<Curve>,
}

#[derive(PartialEq)]
struct Curve {
    mask: u16,
    packed: u32,
    gain: u8,
}
impl Curve {
    fn force(&self, zone: usize) -> u8 {
        // In gaps hold the preceding level. Before the first zone use its level.
        let previous = self.mask & ((1 << (zone + 1)) - 1);
        let index = if previous == 0 {
            self.mask.trailing_zeros()
        } else {
            previous.ilog2()
        };
        (1 + ((self.packed >> (3 * index)) & 7) as u8) * self.gain
    }
}
impl Effect {
    fn decode(e: &[u8; 11]) -> Self {
        let simple = |mode, start, force, param| Self {
            command: [mode, start, force, param],
            ..Self::default()
        };
        let legacy = |x: u8| {
            if x <= 10 {
                ((x as u16 * 64 + 4) / 10) as u8
            } else {
                x.min(80)
            }
        };
        match e[0] {
            1 | 0x11 if e[2] != 0 => return simple(1, e[1], legacy(e[2]), 0),
            2 | 0x12 if e[2] >= e[1] && e[3] != 0 => {
                return simple(3, e[1], legacy(e[3]), (e[2] - e[1]).max(1));
            }
            6 if e[1] != 0 && e[2] != 0 => return simple(2, e[3], e[2].min(80), e[1].min(63)),
            _ => {}
        }
        let mask = word(&e[1..]);
        if !(1..=1023).contains(&mask) {
            return Self::default();
        }
        let first = mask.trailing_zeros() as usize;
        let last = mask.ilog2() as usize;
        let scale = |i: usize| ((i * 192 + 4) / 10) as u8;
        let start = scale(first);
        let force = 8 * ((e[3] & 7) + 1);
        match e[0] {
            0x21 | 0x26 if e[0] == 0x21 || e[9] > 0 => {
                let packed = dword(&e[3..]) & 0x3fff_ffff;
                let mut levels = [0u8; 10];
                let (mut min, mut max) = (9, 0);
                for (i, v) in levels.iter_mut().enumerate() {
                    if mask & (1 << i) == 0 {
                        continue;
                    }
                    *v = 1 + ((packed >> (3 * i)) & 7) as u8;
                    min = min.min(*v);
                    max = max.max(*v);
                }
                let mut effect = if e[0] == 0x21 {
                    simple(1, start, max * 8, 0)
                } else {
                    let zone = levels.iter().position(|&v| v * 2 >= max).unwrap();
                    let count = levels[zone..].iter().filter(|&&v| v > 0).count();
                    let sum = levels[zone..].iter().map(|&v| v as usize).sum::<usize>();
                    let force = ((sum * 10 + count / 2) / count) as u8 >> u8::from(e[9] < 10);
                    simple(2, scale(zone), force, e[9].min(63))
                };
                if min != max {
                    let gain = if e[0] == 0x21 {
                        8
                    } else if e[9] < 10 {
                        5
                    } else {
                        10
                    };
                    effect.curve = Some(Curve { mask, packed, gain });
                }
                effect
            }
            0x22 if first == last || last == 9 || e[3] & 0x30 != 0x30 => simple(1, start, force, 0),
            0x22 | 0x25 if first < last => simple(3, start, force, scale(last) - start),
            0x23 if e[4] != 0 => simple(2, start, 60, e[4].min(63)),
            0x27 if e[4] != 0 => simple(
                2,
                start,
                10 + 10 * (((e[3] & 7) + ((e[3] >> 3) & 7)) / 2),
                e[4].min(63),
            ),
            _ => Self::default(),
        }
    }
}

#[derive(Default)]
struct Trigger {
    effect: Effect,
    zone: Option<usize>,
    at: Option<Instant>,
    raw: Option<[u8; 11]>,
    last: [u8; 5],
}
impl Trigger {
    fn update(&mut self, block: &[u8], now: Instant, side: &str, log: bool) {
        let bytes: &[u8; 11] = block.try_into().unwrap();
        self.at = Some(now);
        let next = Effect::decode(bytes);
        if self.effect != next {
            self.effect = next;
            self.zone = None;
        }
        if log && self.raw.as_ref() != Some(bytes) {
            self.raw = Some(*bytes);
            let hex = bytes.iter().map(|x| format!("{x:02X}")).collect::<String>();
            let _ = writeln!(
                io::stdout(),
                "TRIG_RAW side={side} mode=0x{:02X} bytes={hex}",
                bytes[0]
            );
        }
    }
    fn render(&mut self, pos: u8, now: Instant, side: &str, log: bool) -> [u8; 5] {
        // Vibration expires even if the game continues to send unrelated reports.
        if self.effect.command[0] == 2
            && self
                .at
                .and_then(|t| now.checked_duration_since(t))
                .is_none_or(|dt| dt >= Duration::from_millis(350))
        {
            self.effect = Effect::default();
            self.zone = None;
        }
        let [mode, start, mut force, param] = self.effect.command;
        if let Some(curve) = &self.effect.curve {
            let raw = pos as usize * 10 / 256;
            let z = self.zone.get_or_insert(raw);
            let boundary = |i: usize| (i * 256).div_ceil(10);
            while *z < raw && pos as usize >= boundary(*z + 1) + 4 {
                *z += 1
            }
            while *z > raw && pos as usize <= boundary(*z) - 4 {
                *z -= 1
            }
            force = curve.force(*z);
        }
        let active = if mode == 0 { 0 } else { 255 };
        let result = [active, mode, start, force, param];
        if log && self.last != result {
            self.last = result;
            let _ = writeln!(
                io::stdout(),
                "TRIG_OUT side={side} pos={pos} active={active} hw_mode={mode} start={start} force={force} param={param}"
            );
        }
        result
    }
}

#[derive(Default)]
pub struct Feedback {
    rumble: Sample,
    energy: Sample,
    transient: Sample,
    wave: Sample,
    edges: Sample,
    kind: u8,
    sequence: u32,
    triggers: [Trigger; 2],
    log: bool,
}

impl Feedback {
    pub fn new() -> Self {
        Self {
            log: std::env::var("BT_TRIGGER_LOG").as_deref() == Ok("1"),
            ..Self::default()
        }
    }
    pub fn received_trigger(&self) -> bool {
        self.triggers.iter().any(|t| t.at.is_some())
    }
    pub fn accept(&mut self, frame: &[u8], now: Instant) -> bool {
        if frame.len() < 3 || word(&frame[1..]) as usize != frame.len() - 3 {
            return false;
        }
        let p = &frame[3..];
        match (frame[0], p.len()) {
            (1, 30) => {
                if p[0] & 1 != 0 || p[4] & 4 != 0 {
                    self.rumble = Sample::new([p[3] as u16 * 257, p[2] as u16 * 257], now);
                }
                if p[0] & 8 != 0 {
                    self.triggers[0].update(&p[16..27], now, "L", self.log)
                }
                if p[0] & 4 != 0 {
                    self.triggers[1].update(&p[5..16], now, "R", self.log)
                }
            }
            (2, 16) => {
                let pair = |i: usize| Sample::new([word(&p[i..]), word(&p[i + 2..])], now);
                self.energy = pair(4);
                self.transient = pair(12);
            }
            (3, 36 | 64) | (4, 96) => {
                let seq = dword(p);
                if self.kind == frame[0]
                    && self.wave.read(now).is_some()
                    && seq.wrapping_sub(self.sequence) as i32 <= 0
                {
                    return false;
                }
                self.kind = frame[0];
                self.sequence = seq;
                // Trailing speaker peaks are intentionally excluded.
                let pcm = &p[4..if self.kind == 3 { 36 } else { 68 }];
                let mut rms = [0; 2];
                let mut edges = [0; 2];
                for channel in 0..2 {
                    let mut power = 0i64;
                    let mut prev = None;
                    for pair in pcm.as_chunks::<4>().0 {
                        let value = word(&pair[channel * 2..]) as i16;
                        power += i64::from(value).pow(2);
                        if let Some(old) = prev {
                            edges[channel] = edges[channel].max(value.abs_diff(old))
                        }
                        prev = Some(value);
                    }
                    rms[channel] = (2.0 * (power as f64 / (pcm.len() / 4) as f64).sqrt()) as u16;
                }
                self.wave = Sample::new(rms, now);
                self.edges = Sample::new(edges, now);
            }
            _ => return false,
        }
        true
    }
    pub fn grips(&self, now: Instant) -> [u16; 2] {
        let hid = self.rumble.read(now).unwrap_or_default();
        let audio = self
            .wave
            .read(now)
            .or_else(|| self.energy.read(now))
            .unwrap_or_default();
        [hid[0].max(audio[0]), hid[1].max(audio[1])]
    }
    pub fn levels(
        &mut self,
        gain: [i32; 4],
        enabled: bool,
        pos: [u8; 2],
        now: Instant,
    ) -> [u8; 14] {
        let grip = self.grips(now);
        let attack = self
            .edges
            .read(now)
            .or_else(|| self.transient.read(now))
            .unwrap_or_default();
        let hid = self.rumble.read(now).unwrap_or_default();
        let mut out = [0; 14];
        let scale = |v: u16, i: usize, max| {
            ((v as i32 * gain[i].clamp(0, max) + 12850) / 25700).min(255) as u8
        };
        for i in 0..2 {
            out[i] = scale(attack[i].max(hid[i] / 2), i, 100);
            out[i + 2] = scale(grip[i], i + 2, 200);
            if enabled {
                let command = self.triggers[i].render(pos[i], now, ["L", "R"][i], self.log);
                out[4 + i] = command[0];
                out[6 + 4 * i..10 + 4 * i].copy_from_slice(&command[1..]);
            }
        }
        out
    }
}

pub fn self_test() {
    let now = Instant::now();
    let mut state = Feedback::default();
    let mut hid = [0u8; 33];
    hid[..7].copy_from_slice(&[1, 30, 0, 13, 0, 255, 10]);
    hid[8] = 0x26;
    hid[9] = 1;
    hid[17] = 80;
    hid[19] = 0x21;
    hid[20] = 1;
    assert!(state.accept(&hid, now));
    assert_eq!(state.grips(now), [2570, 65535]);
    assert!(!state.accept(&hid[..32], now));
    hid[1] = 29;
    assert!(!state.accept(&hid[..32], now));
    let mut audio = [0; 19];
    audio[..2].copy_from_slice(&[2, 16]);
    audio[7..9].copy_from_slice(&[0x34, 0x12]);
    audio[15..17].fill(255);
    assert!(state.accept(&audio, now));
    assert_eq!(state.grips(now), [0x1234, 65535]);
    let levels = state.levels([100, 0, 200, 500], true, [0; 2], now);
    assert_eq!(
        levels,
        [255, 0, 36, 255, 255, 255, 1, 0, 8, 0, 2, 0, 10, 63]
    );
    hid[1] = 30;
    hid[3] = 8;
    hid[19] = 5;
    assert!(state.accept(&hid, now));
    assert_eq!(
        &state.levels([0; 4], true, [0; 2], now)[..6],
        &[0, 0, 0, 0, 0, 255]
    );
    assert_eq!(state.levels([0; 4], false, [0; 2], now), [0; 14]);
    assert_eq!(state.grips(now - Duration::from_millis(1)), [0; 2]);

    for (block, expected) in [
        ([0x25, 132, 0, 7, 0], [3, 38, 64, 96]),
        ([0x25, 148, 0, 7, 0], [3, 38, 64, 96]),
        ([0x11, 40, 8, 0, 0], [1, 40, 51, 0]),
        ([0x12, 40, 120, 10, 0], [3, 40, 64, 80]),
        ([0x22, 132, 0, 59, 0], [3, 38, 32, 96]),
        ([0x27, 132, 0, 61, 40], [2, 38, 70, 40]),
        ([0x23, 132, 0, 0, 65], [2, 38, 60, 63]),
        ([1, 64, 255, 0, 0], [1, 64, 80, 0]),
        ([2, 64, 160, 255, 0], [3, 64, 80, 96]),
        ([6, 35, 63, 64, 0], [2, 64, 63, 35]),
        ([0x25, 1, 0, 7, 0], [0; 4]),
        ([0x21, 0, 4, 7, 0], [0; 4]),
    ] {
        hid[19..24].copy_from_slice(&block);
        assert!(state.accept(&hid, now));
        for pos in [0, 60, 190] {
            assert_eq!(state.levels([0; 4], true, [pos, 0], now)[6..10], expected);
        }
        if expected[0] != 2 {
            assert_eq!(
                state.levels([0; 4], true, [0; 2], now + Duration::from_secs(1))[6..10],
                expected
            );
        }
    }
    hid[19..26].copy_from_slice(&[0x21, 0xe4, 3, 0, 0, 0x44, 0x1a]);
    state.accept(&hid, now);
    for (pos, force) in [(0, 8), (85, 8), (165, 16), (220, 24), (245, 32)] {
        assert_eq!(
            state.levels([0; 4], true, [pos, 0], now)[6..10],
            [1, 38, force, 0]
        );
    }
    hid[3] = 12;
    hid[8..30].fill(0);
    hid[8] = 0x26;
    hid[17] = 30;
    hid[9] = 3;
    hid[11] = 56;
    hid[20] = 3;
    for (mode, raw, pos, l, r) in [
        (0x21, 56, [25, 27], 8, 80),
        (0x21, 56, [27, 25], 8, 80),
        (0x21, 56, [30, 22], 64, 10),
        (0x21, 56, [25, 27], 64, 10),
        (5, 56, [25, 27], 0, 10),
        (0x21, 56, [25, 27], 8, 10),
        (0x21, 56, [52, 27], 64, 10),
        (0x21, 48, [25, 27], 8, 10),
        (0, 0, [25, 27], 0, 0),
    ] {
        hid[19] = mode;
        hid[22] = raw;
        if mode == 0 {
            hid[8] = 0
        }
        state.accept(&hid, now);
        let levels = state.levels([0; 4], true, pos, now);
        assert_eq!([levels[8], levels[12]], [l, r]);
    }

    hid[8] = 0x27;
    hid[12] = 33;
    hid[19] = 0x21;
    hid[20] = 1;
    state.accept(&hid, now);
    for (elapsed, flags, mode) in [(349, 1, 2), (350, 1, 0), (351, 4, 2)] {
        let stamp = now + Duration::from_millis(elapsed);
        hid[3] = flags;
        state.accept(&hid, stamp);
        let levels = state.levels([0; 4], true, [0; 2], stamp);
        assert_eq!([levels[6], levels[10]], [1, mode]);
    }

    let mut state = Feedback::default();
    for size in [36, 64, 96] {
        let mut pcm = vec![0; size + 3];
        pcm[0] = if size == 96 { 4 } else { 3 };
        pcm[1] = size as u8;
        pcm[3] = size as u8;
        for i in (7..if size == 96 { 71 } else { 39 }).step_by(4) {
            pcm[i..i + 2]
                .copy_from_slice(&if i % 8 == 7 { i16::MAX } else { i16::MIN }.to_le_bytes());
        }
        assert!(state.accept(&pcm, now));
        assert!(!state.accept(&pcm, now));
        assert!(!state.accept(&pcm[..size + 2], now));
        assert_eq!(
            state.levels([100; 4], false, [0; 2], now)[..4],
            [255, 0, 255, 0]
        );
        pcm[3] += 1;
        pcm[7..].fill(0);
        assert!(state.accept(&pcm, now));
        assert_eq!(state.grips(now), [0; 2]);
    }
    assert_eq!(
        state.levels([100; 4], true, [0; 2], now + Duration::from_millis(250)),
        [0; 14]
    );
}
#[test]
fn asb_feedback() {
    self_test();
}

// Seeded fixture generated against Feedback.cs from c78dded. Each update
// contributes its acceptance bit, trigger status, and six timed observations
// of both 16-bit grips and all 14 output bytes. Include both sides of expiry.
#[test]
fn matches_reference_feedback_stream() {
    use sha2::{Digest, Sha256};
    let mut seed = 0x0c78_dded_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 24) as u8
    };
    let modes = [
        0, 1, 2, 5, 6, 0x11, 0x12, 0x21, 0x22, 0x23, 0x25, 0x26, 0x27, 0x88,
    ];
    let types = [
        (1, 30),
        (1, 30),
        (1, 30),
        (1, 30),
        (2, 16),
        (3, 36),
        (3, 64),
        (4, 96),
        (7, 12),
    ];
    let mut state = Feedback::default();
    let mut output = Vec::with_capacity(50_000 * 110);
    let mut now = Instant::now();
    for _ in 0..50_000 {
        let (kind, size) = types[next() as usize % types.len()];
        let mut frame = [0u8; 99];
        frame[0] = kind;
        frame[1] = size as u8;
        for b in &mut frame[3..size + 3] {
            *b = next()
        }
        if kind == 1 {
            for i in [8, 19] {
                frame[i] = modes[next() as usize % modes.len()];
                if frame[i] >= 0x21 {
                    frame[i + 2] &= 3
                }
            }
        }
        now += Duration::from_micros(u64::from(next()) * 100);
        output.push(state.accept(&frame[..size + 3], now) as u8);
        output.push(state.received_trigger() as u8);
        let gains = std::array::from_fn(|_| i32::from(next()) - 10);
        for age in [0, 4, 119, 120, 349, 350] {
            let at = now + Duration::from_millis(age);
            for grip in state.grips(at) {
                output.extend(grip.to_le_bytes());
            }
            output.extend(state.levels(gains, next() % 4 != 0, [next(), next()], at));
        }
    }
    assert_eq!(
        format!("{:X}", Sha256::digest(output)),
        "C4F730B93FAFC7DB9DED69EDCD83ADE73369A5B642CE1EAA209BA28E3159D5BA"
    );
}
