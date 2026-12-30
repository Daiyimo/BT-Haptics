// SPDX-License-Identifier: GPL-3.0-only
//! Shared causal front end. Decisions use uncalibrated audio so a volume
//! adjustment cannot turn speech into a protected transient.
use crate::conditioning::{Gain, Harmonics};
use crate::{protocol::SoundOptions, voice::Voice};
use std::f32::consts::TAU;

#[derive(Default)]
struct Side {
    fast: f32,
    high_base: f32,
    sub: [f32; 4],
    last_high: f32,
    last_sub: f32,
    protect: u16,
    bass_track: BassTrack,
    previous: [f32; 2],
    low_history: [f32; 12],
    low_peaks: [f32; 4],
    high_history: [f32; 4],
    clean_start: bool,
    quiet: u16,
    age: u16,
    last_difference: f32,
    bass_hold: u8,
    sub_gain: f32,
    sub_power: f32,
    recent_power: f32,
}

#[derive(Clone, Copy)]
struct Filters {
    rate: u32,
    fast: f32,
    high: f32,
    sub: [f32; 3],
    slope: f32,
}

impl Filters {
    fn new(rate: u32) -> Self {
        let angle = TAU / rate as f32;
        let k = (angle * 100. * 0.5).tan();
        let norm = 1. / (1. + std::f32::consts::SQRT_2 * k + k * k);
        Self {
            rate,
            slope: (rate as f32 / 48000.).powi(2).clamp(0.07, 12.),
            fast: 1. - (-angle * 165.).exp(),
            high: 1. - (-angle * 2700.).exp(),
            sub: [
                k * k * norm,
                2. * (k * k - 1.) * norm,
                (1. - std::f32::consts::SQRT_2 * k + k * k) * norm,
            ],
        }
    }
}
// A bass fundamental can overlap a male voice. Test whether the same
// oscillator explains the waveform across many cycles, instead of relying
// on a few adjacent zero crossings. Only the bass branch uses this history.
const BINS: usize = 83;
struct BassTrack {
    samples: [f32; 320],
    pos: usize,
    confidence: u8,
}
impl Default for BassTrack {
    fn default() -> Self {
        Self {
            samples: [0.; 320],
            pos: 0,
            confidence: 0,
        }
    }
}
impl BassTrack {
    fn push(&mut self, x: f32, bank: &[f32; BINS], tracking: bool) -> bool {
        self.samples[self.pos] = x;
        self.pos = (self.pos + 1) % self.samples.len();
        if !self.pos.is_multiple_of(8) {
            return false;
        }
        let mut recent = [0.; 320];
        let split = self.samples.len() - self.pos;
        recent[..split].copy_from_slice(&self.samples[self.pos..]);
        recent[split..].copy_from_slice(&self.samples[..self.pos]);
        let energy = recent[192..].iter().map(|v| v * v).sum::<f32>();
        let tail = recent[256..].iter().map(|v| v * v).sum::<f32>();
        if tail < 64. * 0.021_f32.powi(2) {
            self.confidence = 0;
            return false;
        }
        let mut long = 0_f32;
        let mut short = 0_f32;
        let mut sustained = 0_f32;
        for &c in bank {
            let mut a = 0.;
            let mut b = 0.;
            for (i, &v) in recent.iter().rev().enumerate() {
                let next = v + c * a - b;
                b = a;
                a = next;
                if i == 63 {
                    short = short.max(a * a + b * b - c * a * b);
                } else if i == 127 {
                    long = long.max(a * a + b * b - c * a * b);
                }
            }
            sustained = sustained.max(a * a + b * b - c * a * b);
        }
        // Peak sinusoid power normalized by total signal energy (Goertzel).
        // Recover an established tone even when mixed with a louder voice.
        let stable = sustained > (160_f32 * if tracking { 0.038 } else { 0.058 }).powi(2)
            || long > 64. * energy * if tracking { 0.57 } else { 0.82 }
            || short > 32. * tail * if tracking { 0.80 } else { 0.965 };
        self.confidence = if stable {
            self.confidence.saturating_add(1)
        } else {
            0
        };
        self.confidence >= if tracking { 1 } else { 3 }
    }
}
#[derive(Default)]
struct Levels {
    rms: f32,
    low: f32,
    high: f32,
    sub: f32,
    difference: f32,
    slope: f32,
}

impl Side {
    // Use the preceding ~250 ms, never the candidate's own peak. This
    // raises the evidence required for loud centered syllables without
    // normalizing away a directional attack or altering the output gain.
    fn context_scale(&self) -> f32 {
        (self.recent_power.sqrt() / 0.078).clamp(1., 2.4)
    }
    fn analyse(&mut self, pcm: &[[f32; 2]], bass: &mut [[f32; 2]], i: usize, f: Filters) -> Levels {
        let [b, a1, a2] = f.sub;
        let mut energy = [0.; 6];
        self.bass_hold = self.bass_hold.saturating_sub(1);
        for (x, sub) in pcm.iter().zip(bass) {
            let s = x[i];
            self.fast += f.fast * (s - self.fast);
            self.high_base += f.high * (s - self.high_base);
            let mut low = s;
            for z in self.sub.as_chunks_mut::<2>().0 {
                let y = b * low + z[0];
                z[0] = 2. * b * low - a1 * y + z[1];
                z[1] = b * low - a2 * y;
                low = y;
            }
            let slope = (s - 2. * self.previous[0] + self.previous[1]) * f.slope;
            self.previous = [s, self.previous[0]];
            sub[i] = low;
            for (e, v) in
                energy
                    .iter_mut()
                    .zip([s, self.fast, s - self.high_base, low, s - x[1 - i], slope])
            {
                *e += v * v;
            }
        }
        let [rms, low, high, sub, difference, slope] =
            energy.map(|e| (e / pcm.len() as f32).sqrt());
        self.sub_power += 0.05 * (sub * sub - self.sub_power);
        Levels {
            rms,
            low,
            high,
            sub,
            difference,
            slope,
        }
    }
    fn classify(&mut self, v: &Levels, other: &Levels, strict: bool) -> u8 {
        let onset = v.high > self.last_high * 2.4 + 0.009;
        let width = v.difference > 0.018 && v.rms > other.rms * 1.06 && other.rms > 0.003;
        let limit = if strict { 1.3 } else { 1. };
        let centered_limit = limit * self.context_scale();
        self.recent_power += 0.01 * (v.rms.powi(2) - self.recent_power);
        let sharp = v.slope > 0.024 && v.slope > v.high * 0.7;
        let stereo_attack = sharp
            && v.difference > self.last_difference * 3.0 + 0.021 * limit
            && v.high > 0.019
            && v.high > other.high * 1.35
            && other.rms > 0.003;
        self.last_difference += 0.22 * (v.difference - self.last_difference);
        // A clean pitched strike can lack sharp edges. Demand strong channel
        // isolation and a sudden rise, since a delayed copy has width too.
        let isolated = onset
            && self.last_high < 0.003
            && v.slope < 0.2 * v.high
            && v.rms > 0.16 * limit
            && v.rms > 5. * other.rms
            && v.difference > 0.8 * v.rms
            && v.high > 0.012
            && v.low > 0.045;
        let punch = stereo_attack
            || isolated
            || onset
                && ((v.low > 0.06 * centered_limit
                    && v.high > 0.042 * centered_limit
                    && v.slope > 0.032
                    && v.slope > 0.4 * v.high)
                    || (sharp && width && v.high > 0.018 && v.difference > 0.032));
        let prior = self.low_history[4..].iter().copied().fold(0., f32::max);
        let before = prior.max(self.low_history[3]);
        let peak = self.low_history[..3].iter().copied().fold(v.low, f32::max);
        let previous_high = self.high_history.iter().copied().fold(0., f32::max);
        self.high_history.rotate_right(1);
        self.high_history[0] = v.high;
        self.low_history.rotate_right(1);
        self.low_history[0] = v.low;
        // A plosive can drive the low-pass in just one direction. Look for
        // a sustained half-wave followed by a substantial opposite excursion.
        let returns = self.low_peaks.windows(2).any(|p| {
            p[0].abs().min(p[1].abs()) > 0.055 && p[0] * p[1] > 0. && p[0] * self.fast < -0.012
        });
        // A longer, two-sided excursion can still be a kick under loud
        // dialogue even if the preceding sub level masks its first lobe.
        let [a, _, b, c] = self.low_peaks;
        let swing = a * self.fast > 0.005
            && b * c > 0.005
            && a * b < 0.
            && (a + self.fast).abs().min((b + c).abs()) > 0.26 * limit
            && peak > prior * 1.25
            && v.sub > 0.05;
        self.low_peaks.rotate_right(1);
        self.low_peaks[0] = self.fast;
        let clean = before < 0.04 && previous_high < 0.014;
        let deep = (clean || returns)
            && v.sub > 0.082 * centered_limit.min(1.5)
            && v.sub > self.last_sub * 2.15
            && peak > if returns { 0.16 } else { 0.18 }
            && peak > before * 1.5
            && self.low_history[..4]
                .iter()
                .filter(|&&x| x > peak * 0.51)
                .count()
                >= 2
            && v.low > 0.05;
        let detail = onset
            && v.high > 0.075 * limit
            && v.high > v.rms * 0.45
            && v.slope > 0.014
            && v.high > previous_high * 2.0
            && (v.slope < 0.54 * v.high || v.slope > 1.45 * v.high);
        self.last_sub += 0.045 * (v.sub - self.last_sub);
        self.last_high += 0.16 * (v.high - self.last_high);
        self.protect = self.protect.saturating_sub(1);
        let kind = if punch {
            1
        } else if deep || swing {
            2
        } else if detail {
            3
        } else {
            0
        };
        if kind != 0 {
            self.protect = self.protect.max(if kind == 3 { 10 } else { 38 });
        }
        kind
    }
}

#[derive(Default, Clone, Copy)]
pub struct Analysis {
    pub attack: [u8; 2],
    pub tentative: u8,
    pub sub_support: [f32; 2],
    pub probability: u8,
    pub unavailable: bool,
    pub protected: u8,
    pub muted: u8,
    pub low: [u8; 2],
    pub high: [u8; 2],
    pub gain_db: i32,
}

pub struct Sound {
    pub options: SoundOptions,
    pub status: Analysis,
    voice: Option<Voice>,
    harmonics: Option<[Harmonics; 2]>,
    gain: Option<Gain>,
    sides: [Side; 2],
    filters: Filters,
    bank: [f32; BINS],
    pcm: Vec<[f32; 2]>,
    bass: Vec<[f32; 2]>,
    count: usize,
    silent: u16,
    recent_speech: u16,
}

impl Sound {
    pub fn debug_stats(&self) -> Option<String> {
        self.voice.as_ref().map(|v| v.debug_stats())
    }
    pub fn new(rate: u32, options: SoundOptions, live: bool) -> Self {
        let block = ((rate + 200) / 400).max(1) as usize;
        Self {
            options,
            status: Analysis::default(),
            voice: (options.voice > 0 || options.auto_gain)
                .then(|| Voice::new(rate, options.voice == 2, live)),
            harmonics: options
                .harmonic
                .then(|| std::array::from_fn(|_| Harmonics::new(rate))),
            gain: options.auto_gain.then(Gain::default),
            sides: Default::default(),
            filters: Filters::new(rate),
            bank: std::array::from_fn(|i| {
                2. * (TAU * (28 + i) as f32 * block as f32 / rate as f32).cos()
            }),
            pcm: vec![[0.; 2]; block],
            bass: vec![[0.; 2]; block],
            count: 0,
            silent: 0,
            recent_speech: 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn force_voice_unavailable(&mut self) {
        if let Some(voice) = &mut self.voice {
            voice.force_unavailable();
        }
    }

    pub fn reset_gap(&mut self) {
        self.count = 0;
        self.silent = 0;
        self.recent_speech = 0;
        self.status = Analysis::default();
        self.sides = Default::default();
        if let Some(harmonics) = &mut self.harmonics {
            *harmonics = std::array::from_fn(|_| Harmonics::new(self.filters.rate));
        }
        if let Some(gain) = &mut self.gain {
            *gain = Gain::default();
        }
        if let Some(net) = &mut self.voice {
            net.reset();
        }
    }

    pub fn push(&mut self, frame: [f32; 2], mut emit: impl FnMut([f32; 2], u8)) {
        self.pcm[self.count] = frame.map(|s| if s.is_finite() { s.clamp(-4., 4.) } else { 0. });
        self.count += 1;
        if self.count < self.pcm.len() {
            return;
        }
        self.count = 0;
        let mut status = Analysis::default();
        let levels: [Levels; 2] = std::array::from_fn(|i| {
            self.sides[i].analyse(&self.pcm, &mut self.bass, i, self.filters)
        });
        let silent = levels.iter().all(|v| v.rms < 1e-6);
        self.silent = if silent {
            self.silent.saturating_add(1)
        } else {
            0
        };
        if self.silent == 80 {
            self.sides = Default::default();
            if self.options.harmonic {
                self.harmonics = Some(std::array::from_fn(|_| Harmonics::new(self.filters.rate)));
            }
            if let Some(net) = &mut self.voice {
                net.reset();
            }
        }
        let mut speech = false;
        if let Some(net) = &mut self.voice {
            if self.silent < 80 {
                net.feed(&self.pcm);
            }
            status.probability = crate::dsp::percent(net.probability);
            status.unavailable = net.unavailable;
            speech = net.speech();
        }
        self.recent_speech = if speech {
            240
        } else {
            self.recent_speech.saturating_sub(1)
        };
        let mut bass_only = [false; 2];
        for i in 0..2 {
            let v = &levels[i];
            status.low[i] = crate::dsp::percent(v.low);
            status.high[i] = crate::dsp::percent(v.high);
            let side = &mut self.sides[i];
            if self.options.voice != 0
                && !self.options.bypass_protection
                && side.bass_track.push(
                    self.bass[self.pcm.len() - 1][i],
                    &self.bank,
                    side.bass_hold > 0,
                )
            {
                side.bass_hold = 64;
            }
            if v.rms < 0.003 {
                side.quiet = side.quiet.saturating_add(1);
                if side.quiet == 8 {
                    side.bass_track = BassTrack::default();
                    side.bass_hold = 0;
                    side.sub_gain = 0.;
                    side.sub_power = 0.;
                    side.protect = 0;
                }
            } else {
                if side.quiet > 24 {
                    side.age = 0;
                    side.clean_start = false;
                }
                side.age = side.age.saturating_add(1);
                if side.age <= 3 {
                    // An onset can straddle a block boundary. A decisive hit
                    // or a low tone must survive the entire tentative period.
                    side.clean_start |= v.rms > 0.075
                        || (side.age <= 2 && v.rms > 0.025)
                        || (v.rms > 0.013 && v.high < v.rms * 0.058);
                }
                side.quiet = 0;
            }
            status.attack[i] = side.classify(v, &levels[1 - i], self.options.voice == 2);
            if !self.options.bypass_protection && side.protect > 0 {
                status.protected |= 1 << i;
            } else if speech && self.options.voice != 0 {
                status.muted |= 1 << i;
                if !self.options.bypass_protection
                    && (side.bass_hold > 0 || side.sub_gain > 0.)
                    && !silent
                {
                    bass_only[i] = true;
                    status.protected |= 1 << i;
                }
            } else if self.options.voice > 0
                && !status.unavailable
                && v.rms > 0.0001
                && (status.probability >= 6
                    || (!side.clean_start && (side.age < 48 || self.recent_speech > 80)))
                && (v.difference < v.rms * 0.2 || levels[1 - i].rms < 0.002 || v.slope < 0.024)
                && side.bass_hold == 0
            {
                // Suppress uncertain starts and low-confidence syllables
                // between model decisions. A confirmed attack wins above.
                status.tentative |= 1 << i;
            }
        }
        let mut factor = 1.;
        if let Some(gain) = &mut self.gain {
            status.gain_db = gain.update(
                levels[0].rms.max(levels[1].rms),
                silent || speech || status.unavailable,
            );
            factor = gain.factor;
            if factor > 1. {
                let peak = self.pcm.iter().flatten().fold(0_f32, |p, x| p.max(x.abs()));
                factor = factor.min((1. / peak).max(1.));
            }
        }
        // A masked syllable can break the detector's chain of confirmations.
        // Restore only measured, periodic rumble to the damping path. No hit
        // or echo is generated and the ordinary force limits still apply.
        if self.options.voice != 0
            && !self.options.bypass_protection
            && self.recent_speech > 0
            && !silent
        {
            for (i, side) in self.sides.iter().enumerate() {
                if side.bass_hold > 0 && levels[i].rms > 0.003 {
                    status.sub_support[i] =
                        (side.sub_power.sqrt() * 2.5 * side.sub_gain * factor).min(1.);
                }
            }
        }
        self.status = status;
        for (frame, sub) in self.pcm.iter().zip(&self.bass) {
            emit(
                std::array::from_fn(|i| {
                    let x = self.harmonics.as_mut().map_or(frame[i], |h| {
                        h[i].filter(frame[i], status.protected & (1 << i) != 0)
                    });
                    let side = &mut self.sides[i];
                    let step = 80. / self.filters.rate as f32;
                    side.sub_gain = if side.bass_hold > 0 {
                        (side.sub_gain + step).min(1.)
                    } else {
                        (side.sub_gain - step).max(0.)
                    };
                    let signal = if bass_only[i] {
                        sub[i] * 1.26 * side.sub_gain
                    } else if status.muted & (1 << i) != 0 {
                        0.
                    } else if status.tentative & (1 << i) != 0 {
                        x * 0.015
                    } else {
                        x
                    };
                    signal * factor
                }),
                status.muted | status.tentative,
            );
        }
        if let Some(banks) = &mut self.harmonics {
            for bank in banks {
                bank.finish_block();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speaking(bypass: bool) -> Sound {
        let mut front = Sound::new(
            48000,
            SoundOptions {
                voice: 1,
                bypass_protection: bypass,
                ..Default::default()
            },
            false,
        );
        front.voice.as_mut().unwrap().force_speech();
        front
    }

    #[test]
    fn stable_bass_survives_speech_but_a_short_burst_cannot_latch() {
        for rate in [44100, 48000, 96000] {
            let f = Sound::new(rate, SoundOptions::default(), false);
            let mut track = BassTrack::default();
            let mut detected = false;
            for i in 0..160 {
                let phase = TAU * 67. * (i * f.pcm.len()) as f32 / rate as f32;
                detected |= track.push(0.12 * phase.sin(), &f.bank, false);
                if i == 31 {
                    assert!(!detected);
                }
            }
            assert!(detected);
        }
    }

    #[test]
    fn quiet_side_releases_bass_independently_of_the_other_side() {
        let mut f = speaking(false);
        for i in 0..24960 {
            let s = 0.11 * (TAU * 72. * i as f32 / 48000.).sin();
            f.push([if i < 24000 { s } else { 0. }, s], |_, _| {});
            if i == 23999 {
                assert_eq!(f.status.protected, 3);
            }
        }
        assert_eq!(f.status.protected, 2);
        assert_eq!(f.sides[0].sub_gain, 0.);
        assert_eq!(f.sides[0].bass_track.confidence, 0);
    }

    #[test]
    fn tentative_start_distinguishes_soft_speech_from_bass_and_metal() {
        for (hz, amplitude, mask) in [(320., 0.01, 3), (72., 0.06, 0), (1500., 0.06, 0)] {
            let mut f = Sound::new(
                48000,
                SoundOptions {
                    voice: 1,
                    ..Default::default()
                },
                false,
            );
            for i in 0..480 {
                let s = amplitude * (TAU * hz * i as f32 / 48000.).sin();
                f.push([s; 2], |_, _| {});
            }
            assert_eq!(f.status.tentative, mask, "{hz}");
        }
    }

    #[test]
    fn a_delayed_syllable_needs_more_than_stereo_width_to_open_protection() {
        let mut side = Side::default();
        let v = Levels {
            rms: 0.14,
            high: 0.05,
            low: 0.08,
            slope: 0.01,
            difference: 0.15,
            ..Default::default()
        };
        let other = Levels {
            rms: 0.06,
            high: 0.01,
            ..Default::default()
        };
        assert_eq!(side.classify(&v, &other, false), 0);
        assert_eq!(side.protect, 0);
    }

    #[test]
    fn attack_opens_only_one_side_without_waiting_for_speech_window() {
        for bypass in [true, false] {
            let mut f = speaking(bypass);
            let mut output = vec![];
            for i in 0..120 {
                f.push([if i % 2 == 0 { 0.25 } else { -0.25 }, 0.015], |x, _| {
                    output.push(x)
                });
            }
            assert_eq!(output.len(), 120);
            assert!(output.iter().all(|x| x[1] == 0. && (x[0] == 0.) == bypass));
            for _ in 0..9600 {
                f.push([0.; 2], |_, _| {});
            }
            assert_eq!(f.status.protected, 0);
            assert_eq!(f.status.muted, 0);
        }
    }
    #[test]
    fn sub_during_speech_keeps_rumble_but_rejects_vocal_band() {
        let mut front = speaking(false);
        let mut energy = [0.; 2];
        for n in 0..24000 {
            let t = TAU * n as f32 / 48000.;
            front.push([0.1 * (82. * t).sin(), 0.08 * (220. * t).sin()], |v, _| {
                if n >= 19200 {
                    energy[0] += v[0] * v[0];
                    energy[1] += v[1] * v[1];
                }
            });
        }
        assert!(energy[0] > 15. && energy[1] == 0., "{energy:?}");
        assert!(front.status.sub_support[0] > 0.1);
        assert_eq!(front.status.sub_support[1], 0.);
        for _ in 0..120 {
            front.push([0.; 2], |_, _| {});
        }
        assert_eq!(front.status.sub_support, [0.; 2]);
    }
    #[test]
    fn loud_context_raises_center_threshold_but_leaves_stereo_onset_intact() {
        let mut side = Side {
            recent_power: 0.16_f32.powi(2),
            ..Default::default()
        };
        let center = Levels {
            low: 0.07,
            high: 0.05,
            rms: 0.12,
            ..Default::default()
        };
        assert_eq!(side.classify(&center, &center, false), 0);
        let other = Levels {
            rms: 0.03,
            high: 0.01,
            ..Default::default()
        };
        let stereo = Levels {
            difference: 0.09,
            slope: 0.11,
            ..center
        };
        assert_eq!(side.classify(&stereo, &other, false), 1);
    }
}
