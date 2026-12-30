// SPDX-License-Identifier: GPL-3.0-only
//! Flydigi-only optional licensed conditioning front end. Raw observations
//! remain aligned with the actual Sound output block, including at 384kHz.

use crate::{
    dsp::Suppression,
    protocol::Settings,
    sound::{Analysis, Sound},
};
use std::collections::VecDeque;

pub(super) struct FlydigiFront {
    rate: u32,
    live: bool,
    block: usize,
    filter: Suppression,
    sound: Option<Box<Sound>>,
    raw: VecDeque<[f32; 2]>,
}

impl FlydigiFront {
    pub(super) fn new(rate: u32, settings: &Settings, live: bool) -> Self {
        let block = ((rate + 200) / 400).max(1) as usize;
        let enabled =
            settings.sound.voice != 0 || settings.sound.harmonic || settings.sound.auto_gain;
        Self {
            rate,
            live,
            block,
            filter: Suppression::new(rate),
            sound: enabled.then(|| Box::new(Sound::new(rate, settings.sound, live))),
            raw: VecDeque::with_capacity(if enabled { block } else { 0 }),
        }
    }

    pub(super) fn reset(&mut self, settings: &Settings, live: bool) {
        let options = settings.sound;
        // The model and conditioning allocations only depend on these three
        // structural options, not output gain, style, protection bypass or a
        // 50ms WASAPI/producer pause. Preserve the worker across ordinary gaps.
        let can_reuse = self.live == live
            && self.sound.as_ref().is_some_and(|sound| {
                sound.options.voice == options.voice
                    && sound.options.harmonic == options.harmonic
                    && sound.options.auto_gain == options.auto_gain
            });
        if can_reuse {
            let sound = self.sound.as_mut().unwrap();
            sound.options = options;
            sound.reset_gap();
            self.filter = Suppression::new(self.rate);
            self.raw.clear();
        } else if self.sound.is_none()
            && options.voice == 0
            && !options.harmonic
            && !options.auto_gain
        {
            self.filter = Suppression::new(self.rate);
            self.raw.clear();
            self.live = live;
        } else {
            *self = Self::new(self.rate, settings, live);
        }
    }

    pub(super) fn push(
        &mut self,
        frame: [f32; 2],
        settings: &Settings,
        mut emit: impl FnMut([f32; 2], [f32; 2], u8),
    ) -> Result<usize, &'static str> {
        let Some(sound) = &mut self.sound else {
            emit(frame, self.filter.apply(frame, settings), 0);
            return Ok(1);
        };
        // Sound itself processes exactly one 2.5ms block. Do not allocate
        // an array per audio sample, or truncate a block at higher rates.
        if self.raw.len() >= self.block {
            return Err("FLYDIGI_FRONT_ALIGNMENT_OVERFLOW");
        }
        self.raw.push_back(frame);
        let mut count = 0usize;
        let mut missing = false;
        sound.push(frame, |processed, muted| {
            if let Some(raw) = self.raw.pop_front() {
                emit(raw, processed, muted);
                count += 1;
            } else {
                missing = true;
            }
        });
        if missing || count > 0 && (count != self.block || !self.raw.is_empty()) {
            return Err("FLYDIGI_FRONT_ALIGNMENT_MISMATCH");
        }
        Ok(count)
    }

    pub(super) fn analysis(&self) -> Analysis {
        self.sound.as_ref().map(|s| s.status).unwrap_or_default()
    }

    #[cfg(test)]
    fn queue_len(&self) -> usize {
        self.raw.len()
    }

    #[cfg(test)]
    fn debug_stats(&self) -> Option<String> {
        self.sound.as_ref().and_then(|s| s.debug_stats())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::{FlydigiLayers, GripStyle};
    use std::time::{Duration, Instant};

    #[test]
    fn front_emits_exact_raw_order_including_high_rates_and_resets_partial_blocks() {
        for rate in [8_000, 44_100, 48_000, 96_000, 384_000] {
            let mut settings = Settings::default();
            settings.sound.harmonic = true;
            let mut front = FlydigiFront::new(rate, &settings, false);
            let block = front.block;
            let mut seen = Vec::new();
            let original_capacity = front.raw.capacity();
            // Distinct raw samples make silent-side substitution, reordering
            // and truncating a block at 512 easy to detect.
            for i in 0..3 * block {
                let input = [(i + 1) as f32 / 10000.0, -((i + 2) as f32) / 10000.0];
                front
                    .push(input, &settings, |raw, processed, _| {
                        assert!(processed.into_iter().all(f32::is_finite));
                        seen.push(raw);
                    })
                    .unwrap();
                assert!(front.queue_len() < block);
                assert_eq!(front.raw.capacity(), original_capacity);
            }
            assert_eq!(seen.len(), 3 * block);
            for (i, raw) in seen.iter().enumerate() {
                assert_eq!(
                    *raw,
                    [(i + 1) as f32 / 10000.0, -((i + 2) as f32) / 10000.0]
                );
            }
            for _ in 0..block / 2 {
                assert_eq!(
                    front
                        .push([0.9, 0.8], &settings, |_, _, _| panic!("partial old block"))
                        .unwrap(),
                    0
                );
            }
            front.reset(&settings, false);
            assert_eq!(front.queue_len(), 0);
            let mut after = 0;
            for _ in 0..block {
                front
                    .push([0.0, 0.0], &settings, |raw, _, _| {
                        assert_eq!(raw, [0.0; 2]);
                        after += 1;
                    })
                    .unwrap();
            }
            assert_eq!(after, block);
            settings.sound.harmonic = false;
            front.reset(&settings, false);
            assert_eq!(
                front
                    .push([0.11, 0.0], &settings, |raw, _, _| assert_eq!(
                        raw,
                        [0.11, 0.0]
                    ))
                    .unwrap(),
                1
            );
        }
    }

    #[test]
    fn repeated_gap_and_style_changes_retain_one_voice_model_and_clear_old_pcm() {
        let mut settings = Settings::default();
        settings.sound.voice = 1;
        settings.sound.harmonic = true;
        let mut front = FlydigiFront::new(48000, &settings, true);
        let pointer = std::ptr::from_ref(&**front.sound.as_ref().unwrap());
        let start = front.debug_stats().unwrap();
        for i in 0..100 {
            for _ in 0..(front.block / 2) {
                assert_eq!(
                    front
                        .push([0.8, 0.0], &settings, |_, _, _| panic!(
                            "partial stale block"
                        ))
                        .unwrap(),
                    0
                );
            }
            settings.sound.flydigi_rich = i % 2 == 0;
            settings.sound.bypass_protection = i % 2 != 0;
            front.reset(&settings, true);
            assert_eq!(front.queue_len(), 0);
            assert_eq!(
                pointer,
                std::ptr::from_ref(&**front.sound.as_ref().unwrap())
            );
        }
        assert_ne!(
            front.debug_stats().unwrap(),
            start,
            "voice reset advances the old worker epoch"
        );
        for _ in 0..front.block {
            front
                .push([0., 0.], &settings, |raw, _, _| assert_eq!(raw, [0., 0.]))
                .unwrap();
        }
    }

    #[test]
    fn front_model_unavailable_keeps_explicit_status_and_does_not_fabricate_audio() {
        let mut settings = Settings::default();
        settings.sound.voice = 1;
        settings.sound.auto_gain = true;
        let mut front = FlydigiFront::new(48_000, &settings, false);
        front.sound.as_mut().unwrap().force_voice_unavailable();
        let mut dsp = FlydigiLayers::new(48_000);
        // Non-linguistic synthetic stereo; right raw/source always zero.
        for i in 0..48_000 {
            let frame = [
                0.25 * (std::f32::consts::TAU * 80.0 * i as f32 / 48_000.0).sin(),
                0.0,
            ];
            front
                .push(frame, &settings, |raw, processed, muted| {
                    assert_eq!(raw[1], 0.0);
                    assert_eq!(processed[1], 0.0);
                    dsp.push_protected(raw, processed, 1.0, settings.grip, muted);
                })
                .unwrap();
        }
        assert!(front.analysis().unavailable);
        assert_eq!(front.analysis().gain_db, 0, "VAD-unavailable freezes AGC");
        assert_eq!(dsp.output(settings.grip, 64, GripStyle::Clear)[1], 0);
    }

    fn percentile(values: &mut [u128], p: usize) -> u128 {
        values.sort_unstable();
        values[((values.len() - 1) * p).div_ceil(100)]
    }

    #[test]
    #[ignore = "explicit synthetic CPU timing benchmark; no hardware"]
    fn front_release_synthetic_realtime_benchmark() {
        // Deliberately paced synthetic blocks allow the existing in-process
        // asynchronous VAD to run; never opens any audio device or hardware.
        // Re-run alone in `cargo test --release ... --test-threads=1`.
        let rate = 48_000u32;
        let block = 480usize;
        let blocks = 120;
        let fixture: Vec<[f32; 2]> = (0..block * blocks)
            .map(|i| {
                let t = i as f32 / rate as f32;
                [
                    0.2 * (std::f32::consts::TAU * 72.0 * t).sin()
                        + 0.09 * (std::f32::consts::TAU * 631.0 * t).sin(),
                    0.15 * (std::f32::consts::TAU * 112.0 * t).sin()
                        + 0.06 * (std::f32::consts::TAU * 1470.0 * t).sin(),
                ]
            })
            .collect();
        for enabled in [false, true] {
            for run in 0..3 {
                let mut settings = Settings::default();
                if enabled {
                    settings.sound.voice = 1;
                    settings.sound.harmonic = true;
                    settings.sound.auto_gain = true;
                }
                let mut front = FlydigiFront::new(rate, &settings, true);
                let mut dsp = FlydigiLayers::new(rate);
                let mut times = Vec::with_capacity(blocks);
                let mut high = 0;
                let mut missed = 0;
                let cpu_start = process_cpu_100ns();
                let start = Instant::now();
                for i in 0..blocks {
                    let at = Instant::now();
                    for frame in &fixture[i * block..(i + 1) * block] {
                        front
                            .push(*frame, &settings, |raw, processed, muted| {
                                dsp.push_protected(raw, processed, 1.0, settings.grip, muted)
                            })
                            .unwrap();
                        high = high.max(front.queue_len());
                    }
                    if (i + 1) % 5 == 0 {
                        std::hint::black_box(dsp.output(settings.grip, 64, GripStyle::Clear));
                        dsp.consume_peaks();
                    }
                    times.push(at.elapsed().as_micros());
                    let due = start + Duration::from_millis((i + 1) as u64 * 10);
                    if let Some(wait) = due.checked_duration_since(Instant::now()) {
                        std::thread::sleep(wait);
                    } else {
                        missed += 1;
                    }
                }
                let cpu = process_cpu_100ns().saturating_sub(cpu_start) as f64 / 10_000.0;
                let elapsed = start.elapsed().as_secs_f64() * 1000.0;
                let work = times.iter().sum::<u128>() as f64 / 1000.0;
                let p50 = percentile(&mut times, 50);
                let p95 = percentile(&mut times, 95);
                let p99 = percentile(&mut times, 99);
                eprintln!(
                    "FLYDIGI_FRONT_BENCH front={enabled} run={run} block_us={p50}/{p95}/{p99} work_ms={work:.2} cpu_ms={cpu:.2} elapsed_ms={elapsed:.2} max_raw_queue={high} missed={missed} unavailable={} {:?}",
                    front.analysis().unavailable,
                    front.debug_stats()
                );
                assert!(high < front.block);
            }
        }
    }

    fn process_cpu_100ns() -> u64 {
        use windows::Win32::{
            Foundation::FILETIME,
            System::Threading::{GetCurrentProcess, GetProcessTimes},
        };
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            )
            .unwrap();
        }
        let word = |v: FILETIME| (u64::from(v.dwHighDateTime) << 32) | u64::from(v.dwLowDateTime);
        word(kernel) + word(user)
    }
}
