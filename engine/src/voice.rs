// SPDX-License-Identifier: GPL-3.0-only
//! Streaming Silero inference. No model calls or blocking sends in live capture.
use silero_vad_crs::SileroVad;
use std::{
    collections::VecDeque,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
};

type Window = [f32; 512];
type Job = (u64, Window);
type Score = (u64, f32);
// Scores are applied at a fixed audio-feed boundary after their window. Both
// inline and worker inference therefore make the same decision on the same
// audio frame, and the capture callback never waits for the worker.
const APPLY_DELAY_FEEDS: u64 = 4;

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
    pub dbg_sent: u64,
    pub dbg_dropped: u64,
    pub dbg_received: u64,
    pub dbg_rejected: u64,
    pub dbg_max_lag: u64,
    blocks_done: u64,
    block_frames: usize,
    in_block: usize,
    sent_at: VecDeque<(u64, u64)>,
    pending: VecDeque<(u64, u64, f32)>,
    pub dbg_max_feed_lag: u64,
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
            dbg_sent: 0,
            dbg_dropped: 0,
            dbg_received: 0,
            dbg_rejected: 0,
            dbg_max_lag: 0,
            blocks_done: 0,
            block_frames: ((rate + 200) / 400).max(1) as usize,
            in_block: 0,
            sent_at: VecDeque::new(),
            pending: VecDeque::new(),
            dbg_max_feed_lag: 0,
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
        self.unavailable = matches!(self.backend, Backend::Failed);
        self.in_block = 0;
        self.pending.clear();
        self.sent_at.clear();
        if let Backend::Inline(net) = &mut self.backend {
            net.reset();
        }
    }

    fn apply_score(&mut self, (seq, p): Score) {
        self.dbg_max_lag = self.dbg_max_lag.max(self.seq.saturating_sub(seq));
        if seq <= self.accepted || self.seq - seq > 2 || !p.is_finite() {
            self.dbg_rejected += 1;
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
    pub fn debug_stats(&self) -> String {
        format!(
            "VOICE_STATS sent={} dropped={} received={} rejected={} max_lag={} max_feed_lag={} seq={} accepted={} unavailable={}",
            self.dbg_sent,
            self.dbg_dropped,
            self.dbg_received,
            self.dbg_rejected,
            self.dbg_max_lag,
            self.dbg_max_feed_lag,
            self.seq,
            self.accepted,
            self.unavailable
        )
    }

    #[cfg(test)]
    pub(crate) fn force_unavailable(&mut self) {
        self.fail();
    }

    #[cfg(test)]
    pub fn force_speech(&mut self) {
        self.hold = 100;
    }

    pub fn feed(&mut self, frames: &[[f32; 2]]) {
        // Drain finished worker scores without blocking the capture thread.
        let mut disconnected = false;
        if let Backend::Worker(_, rx) = &self.backend {
            loop {
                match rx.try_recv() {
                    Ok(score) => {
                        self.dbg_received += 1;
                        let sent = self
                            .sent_at
                            .iter()
                            .position(|(s, _)| *s == score.0)
                            .map(|index| self.sent_at.remove(index).unwrap().1);
                        if let Some(sent) = sent {
                            let lag = self.blocks_done.saturating_sub(sent);
                            self.dbg_max_feed_lag = self.dbg_max_feed_lag.max(lag);
                            self.pending
                                .push_back((sent + APPLY_DELAY_FEEDS, score.0, score.1));
                        } else {
                            // Unknown or already-reset sequence: apply at the
                            // current boundary and let apply_score reject stale.
                            self.pending.push_back((self.blocks_done, score.0, score.1));
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if disconnected {
            self.fail();
        }
        let mut failed_send = false;
        for &[l, r] in frames {
            if self.in_block == 0 {
                // Apply both inline and worker scores on the same audio-block
                // boundary, without ever waiting for the inference thread.
                while self
                    .pending
                    .front()
                    .is_some_and(|&(apply_at, _, _)| apply_at <= self.blocks_done)
                {
                    let (_, seq, p) = self.pending.pop_front().unwrap();
                    self.apply_score((seq, p));
                }
            }
            self.in_block += 1;
            if self.in_block == self.block_frames {
                self.in_block = 0;
                self.blocks_done += 1;
            }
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
                let apply_at = self.blocks_done + APPLY_DELAY_FEEDS;
                match &mut self.backend {
                    Backend::Inline(net) => match net.forward_chunk(&self.frame) {
                        Ok(p) => self.pending.push_back((apply_at, self.seq, p)),
                        Err(_) => self.fail(),
                    },
                    Backend::Worker(tx, _) => {
                        self.dbg_sent += 1;
                        self.sent_at.push_back((self.seq, self.blocks_done));
                        while self.sent_at.len() > 16 {
                            self.sent_at.pop_front();
                        }
                        match tx.try_send((self.seq, self.frame)) {
                            Ok(()) => {}
                            Err(mpsc::TrySendError::Full(_)) => self.dbg_dropped += 1,
                            Err(mpsc::TrySendError::Disconnected(_)) => {
                                self.dbg_dropped += 1;
                                failed_send = true;
                            }
                        }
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
        if failed_send {
            self.fail();
        }
    }
    fn fail(&mut self) {
        self.backend = Backend::Failed;
        self.pending.clear();
        self.sent_at.clear();
        self.unavailable = true;
        self.probability = 0.;
        self.hold = 0;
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
            v.apply_score((1, threshold - 0.01));
            assert!(!v.speech());
            v.seq += 1;
            v.apply_score((2, threshold));
            for n in 1..=frames {
                assert!(v.speech());
                v.seq += 1;
                v.apply_score((2 + n, 0.));
            }
            assert!(!v.speech());
        }
    }

    #[test]
    fn reset_rejects_old_results_and_stalled_model_releases() {
        let mut v = Voice::new(48000, false, false);
        v.seq = 1;
        v.apply_score((1, 0.9));
        assert!(v.speech());
        v.unavailable = true;
        v.reset();
        assert!(!v.unavailable);
        v.apply_score((1, 1.));
        assert!(!v.speech());
        v.backend = Backend::Failed;
        v.reset();
        assert!(v.unavailable);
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
    #[test]
    fn bench_silero_timing() {
        let t = std::time::Instant::now();
        let mut v = SileroVad::new().unwrap();
        eprintln!("silero init {:?}", t.elapsed());
        let chunk = [0.1f32; 512];
        let t = std::time::Instant::now();
        for _ in 0..20 {
            let _ = v.forward_chunk(&chunk).unwrap();
        }
        eprintln!("20 forward_chunk {:?}", t.elapsed());
    }
    #[test]
    fn live_worker_matches_inline_on_the_same_audio_boundary() {
        let samples: Vec<[f32; 2]> = (0..12_000)
            .map(|i| {
                let t = i as f32 / 48_000.;
                let value = 0.4 * (std::f32::consts::TAU * 300. * t).sin();
                [value, value]
            })
            .collect();
        let mut inline = Voice::new(48_000, false, false);
        let mut live = Voice::new(48_000, false, true);
        for (index, chunk) in samples.chunks(120).enumerate() {
            if index.is_multiple_of(4) && index > 0 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            inline.feed(chunk);
            live.feed(chunk);
            assert_eq!(inline.probability, live.probability);
            assert_eq!(inline.speech(), live.speech());
            assert_eq!(inline.unavailable, live.unavailable);
        }
        assert!(live.dbg_sent > 0);
        assert_eq!(live.dbg_dropped, 0);
        assert!(live.dbg_max_feed_lag <= APPLY_DELAY_FEEDS);
    }
    #[test]
    fn stalled_worker_never_blocks_capture_and_queue_is_bounded() {
        let mut v = Voice::new(48_000, false, false);
        let (tx, _jobs) = mpsc::sync_channel(2);
        let (_scores, rx) = mpsc::sync_channel(3);
        v.backend = Backend::Worker(tx, rx);
        let start = std::time::Instant::now();
        v.feed(&[[0.; 2]; 1536]);
        let one = start.elapsed();
        v.feed(&[[0.; 2]; 3072]);
        let total = start.elapsed();
        assert!(one < std::time::Duration::from_millis(20), "{one:?}");
        assert!(total < std::time::Duration::from_millis(50), "{total:?}");
        assert!(v.unavailable && !v.speech());
        assert!(v.dbg_dropped > 0);
    }
    #[test]
    fn pending_score_cannot_reenable_a_disconnected_backend() {
        let mut v = Voice::new(48_000, false, false);
        let (tx, _jobs) = mpsc::sync_channel(2);
        let (scores, rx) = mpsc::sync_channel(3);
        v.backend = Backend::Worker(tx, rx);
        for _ in 0..13 {
            v.feed(&[[0.; 2]; 120]);
        }
        scores.send((1, 0.97)).unwrap();
        drop(scores);
        for _ in 0..6 {
            v.feed(&[[0.; 2]; 120]);
            assert!(v.unavailable && !v.speech());
            assert_eq!(v.probability, 0.);
            assert!(v.pending.is_empty() && v.sent_at.is_empty());
        }
    }
    #[test]
    fn disconnected_worker_degrades_without_blocking() {
        let mut v = Voice::new(48_000, false, false);
        let (tx, jobs) = mpsc::sync_channel(2);
        drop(jobs);
        let (_scores, rx) = mpsc::sync_channel(3);
        v.backend = Backend::Worker(tx, rx);
        let start = std::time::Instant::now();
        v.feed(&[[0.; 2]; 1536]);
        assert!(
            start.elapsed() < std::time::Duration::from_millis(20),
            "{:?}",
            start.elapsed()
        );
        assert!(matches!(v.backend, Backend::Failed));
        assert!(v.unavailable && !v.speech());
        v.reset();
        assert!(v.pending.is_empty() && v.sent_at.is_empty());
        v.feed(&[[0.; 2]; 240]);
        assert!(v.unavailable);
    }
}
