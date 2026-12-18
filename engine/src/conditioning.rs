// SPDX-License-Identifier: GPL-3.0-only
//! Optional, causal conditioning for the six-channel input.
use std::f32::consts::TAU;

const BANDS: usize = 16;
const HISTORY: usize = 11;

#[derive(Default)]
struct Band {
    b: f32,
    a1: f32,
    a2: f32,
    z: [f32; 2],
    energy: f32,
    history: [f32; HISTORY],
    mask: f32,
}

// A constant-Q bank with a time/frequency median mask. Subtract only
// narrow stationary components from the dry signal. No lookahead.
pub struct Harmonics {
    bands: [Band; BANDS],
    blocks: usize,
    slot: usize,
}
fn median<const N: usize>(mut x: [f32; N]) -> f32 {
    *x.select_nth_unstable_by(N / 2, f32::total_cmp).1
}

impl Harmonics {
    pub fn new(rate: u32) -> Self {
        let bands = std::array::from_fn(|i| {
            let w = TAU * 240. * 2_f32.powf(i as f32 / 3.) / rate as f32;
            if w > 2.95 {
                return Band::default();
            }
            let alpha = w.sin() / 9.;
            Band {
                b: alpha / (1. + alpha),
                a1: -2. * w.cos() / (1. + alpha),
                a2: (1. - alpha) / (1. + alpha),
                ..Default::default()
            }
        });
        Self {
            bands,
            blocks: 0,
            slot: 0,
        }
    }

    pub fn filter(&mut self, x: f32, protect: bool) -> f32 {
        let mut tonal = 0.;
        for b in &mut self.bands {
            let y = b.b * x + b.z[0];
            b.z[0] = b.z[1] - b.a1 * y;
            b.z[1] = -b.b * x - b.a2 * y;
            b.energy += y * y;
            tonal += b.mask * y;
        }
        if protect || x == 0. { x } else { x - tonal }
    }

    pub fn finish_block(&mut self) {
        self.blocks += 1;
        if self.blocks < 4 {
            return;
        }
        self.blocks = 0;
        let power: [f32; BANDS] = std::array::from_fn(|i| self.bands[i].energy);
        for (i, b) in self.bands.iter_mut().enumerate() {
            let harmonic = median(b.history);
            let percussive = median::<5>(std::array::from_fn(|j| {
                power[(i + j).saturating_sub(2).min(BANDS - 1)]
            }));
            // Fast increases defeat the mask before the next median update.
            let target = if power[i] > 2.5 * harmonic {
                0.
            } else {
                (1. - (2. * percussive + 1e-6) / (harmonic + 1e-6)).clamp(0., 0.85)
            };
            b.mask += (target - b.mask) * if target < b.mask { 1. } else { 0.22 };
            b.history[self.slot] = power[i];
            b.energy = 0.;
        }
        self.slot = (self.slot + 1) % HISTORY;
    }
}

pub struct Gain {
    history: [u8; 150],
    histogram: [usize; 61],
    slot: usize,
    blocks: usize,
    peak: f32,
    db: f32,
    pub factor: f32,
}
impl Default for Gain {
    fn default() -> Self {
        Self {
            history: [0; 150],
            histogram: [0; 61],
            slot: 0,
            blocks: 0,
            peak: 0.,
            db: 0.,
            factor: 1.,
        }
    }
}
impl Gain {
    pub fn update(&mut self, rms: f32, freeze: bool) -> i32 {
        self.blocks += 1;
        self.peak = self.peak.max(rms);
        if self.blocks == 8 {
            self.blocks = 0;
            let peak = std::mem::take(&mut self.peak);
            if !freeze && peak > 0.003 {
                let level = (60. + 20. * peak.log10()).round().clamp(1., 60.) as u8;
                let old = self.history[self.slot] as usize;
                if old != 0 {
                    self.histogram[old] -= 1;
                }
                self.history[self.slot] = level;
                self.slot = (self.slot + 1) % self.history.len();
                self.histogram[level as usize] += 1;
                let total = self.histogram.iter().sum::<usize>();
                if total >= 25 {
                    let mut count = 0;
                    for (i, n) in self.histogram.iter().enumerate() {
                        count += n;
                        if count * 10 >= total * 9 {
                            // Peak block RMS p90 target -18 dBFS. +1/-3 dB/s.
                            let target = (42. - i as f32).clamp(-6., 6.);
                            self.db += (target - self.db).clamp(-0.06, 0.02);
                            self.factor = 10_f32.powf(self.db / 20.);
                            break;
                        }
                    }
                }
            }
        }
        self.db.round() as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gain_capped_and_frozen() {
        let mut g = Gain::default();
        for _ in 0..4000 {
            g.update(0.01, false);
        }
        assert_eq!(g.db, 6.);
        for _ in 0..4000 {
            g.update(0.8, false);
        }
        assert_eq!(g.db, -6.);
        for _ in 0..4000 {
            g.update(0.01, true);
            g.update(0., true);
        }
        assert_eq!(g.db, -6.);
    }
    #[test]
    fn harmonic_notch_keeps_sub_and_attack() {
        for freq in [960., 72.] {
            let mut h = Harmonics::new(48000);
            let mut energy = 0.;
            for n in 0..24000 {
                let x = (TAU * freq * n as f32 / 48000.).sin();
                let y = h.filter(x, false);
                if n >= 19200 {
                    energy += y * y;
                }
                if n % 120 == 119 {
                    h.finish_block();
                }
            }
            assert_eq!(h.filter(0.7, true), 0.7);
            if freq > 100. {
                assert!(energy < 750., "{energy}");
            } else {
                assert!(energy > 2200.);
            }
        }
    }
}
