// SPDX-License-Identifier: GPL-3.0-only
//! Pure Flydigi feedback fusion over actual validated ASB sources. Existing
//! Betong output unchanged. No HID, virtual device, or mechanical write.
use crate::feedback::{Feedback, FlydigiFeedbackSources};
use std::time::{Duration, Instant};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForceIntent {
    pub stroke: u8,
    pub resistance: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    None,
    RearPcm,
    NativeEnergy,
    Hid,
    Supplement,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Supplement {
    pub epoch: u64,
    pub at: Instant,
    pub pair: [u16; 2],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preview {
    pub grips: [u8; 2],
    pub source: Source,
    pub force: [Option<ForceIntent>; 2],
}
impl Preview {
    fn zero() -> Self {
        Self {
            grips: [0; 2],
            source: Source::None,
            force: [None; 2],
        }
    }
}
pub struct FlydigiNativeFusion {
    epoch: u64,
    opened: Instant,
    selected: Source,
    barrier_at: Option<Instant>,
    last_pcm: [Option<(u32, Instant)>; 2],
    last: Preview,
}
impl FlydigiNativeFusion {
    pub fn new(epoch: u64, now: Instant) -> Self {
        Self {
            epoch,
            opened: now,
            selected: Source::None,
            barrier_at: None,
            last_pcm: [None; 2],
            last: Preview::zero(),
        }
    }
    pub fn reset(&mut self, epoch: u64, now: Instant) {
        *self = Self::new(epoch, now);
        self.barrier_at = Some(now);
    }
    pub fn mix(
        &mut self,
        epoch: u64,
        s: &FlydigiFeedbackSources,
        supplement: Option<Supplement>,
        now: Instant,
    ) -> Preview {
        let valid = |at: Option<Instant>| {
            at.is_some_and(|at| {
                at >= self.opened
                    && now
                        .checked_duration_since(at)
                        .is_some_and(|age| age < Duration::from_millis(120))
            })
        };
        if epoch != self.epoch || now < self.opened {
            self.last = Preview::zero();
            return self.last;
        }
        if let Some(at) = s.at[0].filter(|_| s.pcm.is_some() && valid(s.at[0])) {
            let Some(i) = s
                .pcm_kind
                .checked_sub(3)
                .filter(|v| *v < 2)
                .map(usize::from)
            else {
                self.last = Preview::zero();
                return self.last;
            };
            if let Some((seq, old_at)) = self.last_pcm[i]
                && at != old_at
                && (at < old_at || s.pcm_sequence.wrapping_sub(seq) as i32 <= 0)
            {
                self.last = Preview::zero();
                return self.last;
            }
            self.last_pcm[i] = Some((s.pcm_sequence, at));
        }
        let (kind, base, at) = if let Some(p) = s.pcm.filter(|_| valid(s.at[0])) {
            (Source::RearPcm, p, s.at[0])
        } else if let Some(p) = s.energy.filter(|_| valid(s.at[1])) {
            (Source::NativeEnergy, p, s.at[1])
        } else if let Some(p) = s.hid.filter(|_| valid(s.at[2])) {
            (Source::Hid, p, s.at[2])
        } else {
            (Source::None, [0; 2], None)
        };
        let supp = supplement.filter(|s| {
            s.epoch == epoch
                && s.at >= self.opened
                && now
                    .checked_duration_since(s.at)
                    .is_some_and(|a| a < Duration::from_millis(100))
        });
        let kind = if kind == Source::None && supp.is_some() {
            Source::Supplement
        } else {
            kind
        };
        let stamp = at.or(supp.map(|s| s.at)).or_else(|| {
            s.mechanical_at
                .into_iter()
                .flatten()
                .filter(|at| valid(Some(*at)))
                .max()
        });
        if kind != self.selected && self.selected != Source::None {
            self.barrier_at = Some(now);
            self.selected = kind;
            self.last = Preview::zero();
            return self.last;
        }
        self.selected = kind;
        if let Some(barrier) = self.barrier_at {
            if now.saturating_duration_since(barrier) < Duration::from_millis(50)
                || stamp.is_none_or(|a| a < barrier)
            {
                self.last = Preview::zero();
                return self.last;
            }
            self.barrier_at = None;
        }
        // Explicit same-epoch supplement, capped at 20% amplitude. Never sum
        // two full-scale paths or sustain any old samples past freshness.
        let pair = supp.map_or(base, |s| {
            std::array::from_fn(|i| base[i].max(s.pair[i].min(13_107)))
        });
        let grips = pair.map(|u| ((u32::from(u) * 64 + 32767) / 65535) as u8);
        let force = std::array::from_fn(|i| {
            if valid(s.mechanical_at[i]) {
                s.mechanical[i]
            } else {
                None
            }
        });
        self.last = Preview {
            grips,
            source: kind,
            force,
        };
        self.last
    }
}

/// Fake output owner captures exact independent semantic roles for regression.
/// Mechanical is only a preview. Never pass fake commands to real HID.
#[derive(Default)]
struct FakeOwner {
    grips: [u8; 2],
    force: [Option<ForceIntent>; 2],
}
impl FakeOwner {
    fn apply(&mut self, p: Preview) {
        self.grips = p.grips;
        self.force = p.force;
    }
    fn stop(&mut self) {
        self.apply(Preview::zero());
    }
}
fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = vec![kind];
    f.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    f.extend(payload);
    f
}
fn hid(l: u8, r: u8, wall: bool) -> Vec<u8> {
    let mut p = [0u8; 30];
    p[0] = 1 | if wall { 8 } else { 0 };
    p[2] = r;
    p[3] = l;
    if wall {
        p[16] = 1;
        p[17] = 42;
        p[18] = 8;
    }
    frame(1, &p)
}
fn pcm(seq: u32, l: i16, r: i16) -> Vec<u8> {
    let mut p = [0u8; 64];
    p[..4].copy_from_slice(&seq.to_le_bytes());
    for pair in p[4..36].as_chunks_mut::<4>().0 {
        pair[..2].copy_from_slice(&l.to_le_bytes());
        pair[2..].copy_from_slice(&r.to_le_bytes());
    }
    p[36..].fill(255);
    frame(3, &p)
}
fn energy(l: u16, r: u16) -> Vec<u8> {
    let mut p = [0; 16];
    p[4..6].copy_from_slice(&l.to_le_bytes());
    p[6..8].copy_from_slice(&r.to_le_bytes());
    frame(2, &p)
}
/// Independent oracles used by the *existing* attach=false DS mock loopback.
pub fn software_feedback_selftest() -> Result<(), &'static str> {
    let t = Instant::now();
    let mut feedback = Feedback::default();
    let mut f = FlydigiNativeFusion::new(7, t);
    let mut output = FakeOwner::default();
    if !feedback.accept(&hid(220, 200, true), t)
        || !feedback.accept(&energy(5000, 7000), t)
        || !feedback.accept(&pcm(1, 0, 0), t)
    {
        return Err("ASB fixture rejected");
    }
    let a = f.mix(7, &feedback.flydigi_sources(t), None, t);
    output.apply(a);
    if a.source != Source::RearPcm
        || a.grips != [0, 0]
        || a.force
            != [
                Some(ForceIntent {
                    stroke: 42,
                    resistance: 51,
                }),
                None,
            ]
    {
        return Err("fresh native zero and mechanical role");
    }
    let t1 = t + Duration::from_millis(10);
    feedback.accept(&pcm(2, 16384, -8192), t1);
    let a = f.mix(7, &feedback.flydigi_sources(t1), None, t1);
    output.apply(a);
    if a.grips != [32, 16] {
        return Err("rear PCM excludes speaker and preserves stereo");
    }
    let t2 = t + Duration::from_millis(140);
    feedback.accept(&hid(255, 128, false), t2);
    let a = f.mix(7, &feedback.flydigi_sources(t2), None, t2);
    output.apply(a);
    if a != Preview::zero() {
        return Err("source transition zero barrier");
    }
    let t3 = t2 + Duration::from_millis(51);
    feedback.accept(&hid(255, 128, false), t3);
    let a = f.mix(7, &feedback.flydigi_sources(t3), None, t3);
    output.apply(a);
    if a.source != Source::Hid || a.grips != [64, 32] || a.force != [None; 2] {
        return Err("traditional fallback independent of mechanical");
    }
    let t4 = t3 + Duration::from_millis(130);
    let a = f.mix(7, &feedback.flydigi_sources(t4), None, t4);
    output.apply(a);
    if output.grips != [0, 0] || output.force != [None; 2] {
        return Err("stale source must zero");
    }
    f.reset(8, t4);
    let old = f.mix(
        7,
        &feedback.flydigi_sources(t3),
        Some(Supplement {
            epoch: 7,
            at: t3,
            pair: [65535; 2],
        }),
        t4,
    );
    if old != Preview::zero() {
        return Err("stale generation");
    }
    output.stop();
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_feedback_software_route() {
        software_feedback_selftest().unwrap();
    }
    #[test]
    fn supplement_requires_same_owner_fresh_and_bounded() {
        let t = Instant::now();
        let f = Feedback::default();
        let mut c = FlydigiNativeFusion::new(9, t);
        let s = Supplement {
            epoch: 8,
            at: t,
            pair: [65535, 65535],
        };
        assert_eq!(c.mix(9, &f.flydigi_sources(t), Some(s), t).grips, [0; 2]);
        let s = Supplement {
            epoch: 9,
            at: t,
            pair: [65535, 0],
        };
        assert_eq!(c.mix(9, &f.flydigi_sources(t), Some(s), t).grips, [13, 0]);
        assert_eq!(
            c.mix(
                9,
                &f.flydigi_sources(t + Duration::from_millis(101)),
                Some(s),
                t + Duration::from_millis(101)
            )
            .grips,
            [0, 0]
        );
    }
    #[test]
    fn mechanical_preview_is_independent_and_pcm_replay_after_expiry_is_rejected() {
        let t = Instant::now();
        let mut f = Feedback::default();
        let mut c = FlydigiNativeFusion::new(11, t);
        let mut payload = [0u8; 30];
        payload[0] = 8;
        payload[16] = 1;
        payload[17] = 99;
        payload[18] = 5;
        assert!(f.accept(&frame(1, &payload), t));
        let x = c.mix(11, &f.flydigi_sources(t), None, t);
        assert_eq!(x.grips, [0; 2]);
        assert_eq!(
            x.force[0],
            Some(ForceIntent {
                stroke: 99,
                resistance: 32
            })
        );
        assert!(f.accept(&pcm(1, 16384, 0), t));
        let x = c.mix(11, &f.flydigi_sources(t), None, t);
        assert_eq!(x.grips, [32, 0]);
        let later = t + Duration::from_millis(150);
        assert!(
            f.accept(&pcm(1, 16384, 0), later),
            "legacy North path accepts a new stream after expiry"
        );
        let x = c.mix(11, &f.flydigi_sources(later), None, later);
        assert_eq!(
            x,
            Preview::zero(),
            "Flydigi same epoch never replays identical old sequence"
        );
    }
}
