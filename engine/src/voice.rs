// SPDX-License-Identifier: GPL-3.0-only
//! Streaming Silero inference. No model calls or blocking sends in live capture.
use silero_vad_crs::SileroVad;
use std::sync::mpsc::{self, Receiver, SyncSender};

type Window = [f32; 512];
type Job = (u64, Window);
type Score = (u64, f32);

enum Backend {
    Inline(Box<SileroVad>),
    Worker(SyncSender<Job>, Receiver<Score>),
    Failed,
}

impl Backend {
    fn new(live: bool) -> Self {
        if !live {
            return SileroVad::new()
                .map(|m| Self::Inline(Box::new(m)))
                .unwrap_or(Self::Failed);
        }
        let (tx, rx) = mpsc::sync_channel::<Job>(2);
        let (scores, output) = mpsc::sync_channel(3);
        let worker = std::thread::Builder::new()
            .name("speech".into())
            .spawn(move || {
                let Ok(mut net) = SileroVad::new() else {
                    return;
                };
                let mut last = 0;
                while let Ok((seq, audio)) = rx.recv() {
                    if seq != last + 1 {
                        net.reset();
                    }
                    last = seq;
                    let Ok(p) = net.forward_chunk(&audio) else {
                        break;
                    };
                    if scores.send((seq, p)).is_err() {
                        break;
                    }
                }
            });
        if worker.is_ok() {
            Self::Worker(tx, output)
        } else {
            Self::Failed
        }
    }
}

pub struct Voice {
    backend: Backend,
    rate: u32,
    phase: u32,
    lp: [f32; 3],
    alpha: f32,
    frame: Window,
    used: usize,
    seq: u64,
    accepted: u64,
    hold: u8,
    pub probability: f32,
    pub unavailable: bool,
    strict: bool,
}
impl Voice {
    pub fn new(rate: u32, strict: bool, live: bool) -> Self {
        Self {
            backend: Backend::new(live),
            rate,
            phase: 0,
            lp: [0.; 3],
            alpha: 1. - (-std::f32::consts::TAU * 7300. / rate as f32).exp(),
            frame: [0.; 512],
            used: 0,
            seq: 0,
            accepted: 0,
            hold: 0,
            probability: 0.,
            unavailable: false,
            strict,
        }
    }

    // A discontinuity invalidates queued jobs as well as the recurrent state.
    pub fn reset(&mut self) {
        self.seq += 4;
        self.accepted = self.seq;
        self.used = 0;
        self.phase = 0;
        self.lp = [0.; 3];
        self.hold = 0;
        self.probability = 0.;
        if let Backend::Inline(net) = &mut self.backend {
            net.reset();
        }
    }

    fn score(&mut self, (seq, p): Score) {
        if seq <= self.accepted || self.seq - seq > 2 || !p.is_finite() {
            return;
        }
        self.accepted = seq;
        self.probability = p.clamp(0., 1.);
        self.unavailable = false;
        self.hold = if p >= if self.strict { 0.15 } else { 0.24 } {
            if self.strict { 10 } else { 8 }
        } else {
            self.hold.saturating_sub(1)
        };
    }

    pub fn speech(&self) -> bool {
        self.hold > 0 && !self.unavailable
    }

    #[cfg(test)]
    pub fn force_speech(&mut self) {
        self.hold = 100;
    }

    pub fn feed(&mut self, frames: &[[f32; 2]]) {
        if let Backend::Worker(_, rx) = &self.backend {
            let result = rx.try_recv();
            if let Ok(score) = result {
                self.score(score);
            }
        }
        for &[l, r] in frames {
            let mut x = (l + r) * 0.5;
            if self.rate > 16000 {
                for lp in &mut self.lp {
                    *lp += self.alpha * (x - *lp);
                    x = *lp;
                }
            }
            self.phase += 16000;
            while self.phase >= self.rate {
                self.phase -= self.rate;
                self.frame[self.used] = x;
                self.used += 1;
                if self.used != 512 {
                    continue;
                }
                self.used = 0;
                self.seq += 1;
                match &mut self.backend {
                    Backend::Inline(net) => match net.forward_chunk(&self.frame) {
                        Ok(p) => self.score((self.seq, p)),
                        Err(_) => self.backend = Backend::Failed,
                    },
                    Backend::Worker(tx, _) => {
                        let _ = tx.try_send((self.seq, self.frame));
                    }
                    Backend::Failed => {}
                }
                if self.seq - self.accepted > 2 || matches!(self.backend, Backend::Failed) {
                    self.unavailable = true;
                    self.probability = 0.;
                    self.hold = 0;
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn speech_bridges_short_pauses_and_releases_after_low_scores() {
        for (strict, threshold, frames) in [(false, 0.24, 8), (true, 0.15, 10)] {
            let mut v = Voice::new(48000, strict, false);
            v.seq = 1;
            v.score((1, threshold - 0.01));
            assert!(!v.speech());
            v.seq += 1;
            v.score((2, threshold));
            for n in 1..=frames {
                assert!(v.speech());
                v.seq += 1;
                v.score((2 + n, 0.));
            }
            assert!(!v.speech());
        }
    }

    #[test]
    fn reset_rejects_old_results_and_stalled_model_releases() {
        let mut v = Voice::new(48000, false, false);
        v.seq = 1;
        v.score((1, 0.9));
        assert!(v.speech());
        v.reset();
        v.score((1, 1.));
        assert!(!v.speech());
        v.backend = Backend::Failed;
        v.feed(&[[0.; 2]; 1536]);
        assert!(v.unavailable && !v.speech());
    }
    #[test]
    fn stream_keeps_exact_rate_at_fractional_ratios() {
        for rate in [8000, 44100, 48000, 96000] {
            let mut v = Voice::new(rate, false, false);
            v.feed(&vec![[0.; 2]; rate as usize / 5]);
            assert_eq!((v.seq, v.used), (6, 128));
            assert!(!v.speech() && !v.unavailable);
        }
    }
}
