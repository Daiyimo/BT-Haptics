use crate::{dsp::Band, protocol::GripChannel};

// Fast envelope minus a slow local baseline detects new energy, rather than
// making a steady note produce a steady motor command. All timing is sample based.
pub struct RhythmDsp {
    bands: [[Band; 7]; 2],
    fast: [f32; 6],
    baseline: [f32; 6],
    pulse: [f32; 6],
    fast_decay: f32,
    slow_decay: f32,
    pulse_decay: f32,
    cooldown: [u32; 6],
    rate: u32,
    pub tuning: [GripChannel; 6],
    pub enabled: [bool; 6],
    input: f32,
}
impl RhythmDsp {
    pub fn new(rate: u32) -> Self {
        Self {
            bands: [crate::dsp::FREQUENCIES.map(|hz| Band::new(hz, rate as f32)); 2],
            fast: [0.; 6],
            baseline: [0.; 6],
            pulse: [0.; 6],
            cooldown: [0; 6],
            rate,
            fast_decay: 1. - (-1. / (0.004 * rate as f32)).exp(),
            slow_decay: 1. - (-1. / (0.180 * rate as f32)).exp(),
            pulse_decay: (-1. / (0.024 * rate as f32)).exp(),
            tuning: [GripChannel::default(); 6],
            enabled: [false; 6],
            input: 0.,
        }
    }
    pub fn push(&mut self, samples: [f32; 2], gain: f32) {
        let samples = samples.map(|x| {
            if x.is_finite() {
                (x * gain).clamp(-4., 4.)
            } else {
                0.
            }
        });
        self.input += self.fast_decay
            * ((samples[0] * samples[0] + samples[1] * samples[1]) * 0.5 - self.input);
        for (bands, sample) in self.bands.iter_mut().zip(samples) {
            for band in bands {
                band.push(sample, self.fast_decay)
            }
        }
        for channel in 0..6 {
            let tuning = self.tuning[channel];
            let power: f32 = self.bands[channel % 2]
                .iter()
                .zip(tuning.bands)
                .map(|(b, w)| b.power * w * w)
                .sum();
            let level = power.max(0.).sqrt() * tuning.sensitivity;
            self.fast[channel] += self.fast_decay * (level - self.fast[channel]);
            self.baseline[channel] +=
                self.slow_decay * (self.fast[channel] - self.baseline[channel]);
            self.cooldown[channel] = self.cooldown[channel].saturating_sub(1);
            let onset = self.fast[channel] - self.baseline[channel] * 1.35;
            let threshold = 0.008 + tuning.threshold * 0.12;
            if onset > threshold && self.cooldown[channel] == 0 {
                self.pulse[channel] = (onset * 7.).clamp(0., 1.);
                self.cooldown[channel] = self.rate * 90 / 1000;
            } else {
                self.pulse[channel] *= self.pulse_decay;
                if self.cooldown[channel] > self.rate * 65 / 1000 {
                    self.pulse[channel] = self.pulse[channel].max((onset * 7.).clamp(0., 1.));
                }
            }
        }
    }
    pub fn output(&self) -> [u8; 6] {
        std::array::from_fn(|i| {
            if self.enabled[i] && self.pulse[i] > 0.025 {
                (self.pulse[i] * self.tuning[i].gain * 255.)
                    .round()
                    .clamp(0., 255.) as u8
            } else {
                0
            }
        })
    }
    pub fn level(&self) -> u8 {
        crate::dsp::percent(self.input.max(0.).sqrt())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steady_tone_releases_instead_of_buzzing_forever() {
        let mut dsp = RhythmDsp::new(48000);
        dsp.enabled = [true; 6];
        let mut peak = 0;
        for n in 0..48000 {
            dsp.push(
                [0.4 * (std::f32::consts::TAU * 100. * n as f32 / 48000.).sin(); 2],
                1.,
            );
            peak = peak.max(dsp.output()[0]);
        }
        assert!(peak > 10);
        assert_eq!(dsp.output(), [0; 6]);
    }
    #[test]
    fn fast_beats_have_distinct_peaks_and_quiet_gaps() {
        let mut dsp = RhythmDsp::new(48000);
        dsp.enabled = [true; 6];
        for beat in 0..8 {
            let mut peak = 0;
            let mut onset = None;
            for n in 0..14400 {
                let sample = if n < 1920 {
                    0.6 * (std::f32::consts::TAU * 100. * n as f32 / 48000.).sin()
                } else {
                    0.
                };
                dsp.push([sample; 2], 1.);
                let value = dsp.output()[0];
                peak = peak.max(value);
                if value > 15 && onset.is_none() {
                    onset = Some(n)
                }
            }
            assert!(peak > 20, "beat {beat} missing");
            assert!(onset.unwrap() < 1440, "onset exceeds 30 ms");
            assert_eq!(dsp.output(), [0; 6], "No sustained vibration between beats");
        }
    }
}
