// SPDX-License-Identifier: GPL-3.0-only
//! Pure Flydigi feedback fusion over actual validated ASB sources. Existing
//! Betong output unchanged. No HID, virtual device, or mechanical write.
use crate::{
    feedback::{Feedback, FlydigiFeedbackSources, Lightbar},
    input::{DsInput, FlydigiSample, Pad, Report},
};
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
    /// Mechanical preview only; this type carries no hardware command.
    pub force: [Option<ForceIntent>; 2],
    pub unsupported_force: [Option<u8>; 2],
    /// Virtual color preview; never a physical RGB write.
    pub lightbar: Lightbar,
}
impl Preview {
    pub fn zero() -> Self {
        Self {
            grips: [0; 2],
            source: Source::None,
            force: [None; 2],
            unsupported_force: [None; 2],
            lightbar: Lightbar::None,
        }
    }
}
pub struct FlydigiNativeFusion {
    epoch: u64,
    opened: Instant,
    selected: Source,
    barrier_at: Option<Instant>,
    floor: Option<Instant>,
    last_pcm: [Option<(u32, Instant, [u16; 2])>; 2],
    last: Preview,
}
impl FlydigiNativeFusion {
    pub fn new(epoch: u64, now: Instant) -> Self {
        Self {
            epoch,
            opened: now,
            selected: Source::None,
            barrier_at: None,
            floor: None,
            last_pcm: [None; 2],
            last: Preview::zero(),
        }
    }
    #[cfg(test)]
    pub fn reset(&mut self, epoch: u64, now: Instant) {
        *self = Self::new(epoch, now);
        self.barrier_at = Some(now);
    }
    // Same owner, same PCM sequence history. Input or source loss must not
    // make a previously accepted PCM sequence eligible again.
    fn suspend(&mut self, now: Instant) {
        self.opened = now;
        self.floor = Some(now);
        self.selected = Source::None;
        self.barrier_at = Some(now);
        self.last = Preview::zero();
    }
    // The first owner also has a boundary: pre-input supplements and
    // feedback cannot acquire authority when the first input arrives.
    fn begin_input(&mut self, now: Instant) {
        self.opened = now;
        self.floor = Some(now);
        if self.barrier_at.is_some() {
            self.barrier_at = Some(now);
        }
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
            let pair = s.pcm.unwrap();
            if let Some((seq, old_at, old_pair)) = self.last_pcm[i]
                && (s.pcm_sequence, at, pair) != (seq, old_at, old_pair)
                && (at < old_at || s.pcm_sequence.wrapping_sub(seq) as i32 <= 0)
            {
                self.last = Preview::zero();
                return self.last;
            }
            self.last_pcm[i] = Some((s.pcm_sequence, at, pair));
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
                && self.floor.is_none_or(|floor| s.at > floor)
                && now
                    .checked_duration_since(s.at)
                    .is_some_and(|a| a < Duration::from_millis(100))
        });
        let kind = if kind == Source::None && supp.is_some() {
            Source::Supplement
        } else {
            kind
        };
        // A new supplement or independent request must not authorize a stale
        // higher-priority base. Only the selected source's own timestamp
        // can release its barrier; with no grip source, use explicit roles.
        let stamp = match kind {
            Source::Supplement => supp.map(|s| s.at),
            Source::None => s
                .mechanical_at
                .into_iter()
                .flatten()
                .filter(|at| valid(Some(*at)))
                .chain(s.lightbar_at.filter(|at| *at <= now))
                .max(),
            _ => at,
        };
        if kind != self.selected && self.selected != Source::None {
            self.barrier_at = Some(now);
            self.floor = Some(now);
            self.selected = kind;
            self.last = Preview::zero();
            return self.last;
        }
        self.selected = kind;
        if let Some(barrier) = self.barrier_at {
            if now.saturating_duration_since(barrier) < Duration::from_millis(50)
                || stamp.is_none_or(|a| a <= barrier)
            {
                self.last = Preview::zero();
                return self.last;
            }
            self.barrier_at = None;
        }
        // Explicit same-epoch supplement, capped at 20% amplitude. Never sum
        // two full-scale paths or sustain any old samples past freshness.
        let after_floor = |at: Option<Instant>| {
            at.is_some_and(|at| at >= self.opened && self.floor.is_none_or(|floor| at > floor))
        };
        let supp = supp.filter(|s| after_floor(Some(s.at)));
        let base = if after_floor(at) { base } else { [0; 2] };
        let pair = supp.map_or(base, |s| {
            std::array::from_fn(|i| base[i].max(s.pair[i].min(13_107)))
        });
        let grips = pair.map(|u| ((u32::from(u) * 64 + 32767) / 65535) as u8);
        let force = std::array::from_fn(|i| {
            if valid(s.mechanical_at[i]) && after_floor(s.mechanical_at[i]) {
                s.mechanical[i]
            } else {
                None
            }
        });
        self.last = Preview {
            grips,
            source: kind,
            force,
            unsupported_force: std::array::from_fn(|i| {
                if valid(s.mechanical_at[i]) && after_floor(s.mechanical_at[i]) {
                    s.unsupported_mechanical[i]
                } else {
                    None
                }
            }),
            lightbar: if after_floor(s.lightbar_at) && s.lightbar_at.is_some_and(|at| at <= now) {
                s.lightbar
            } else {
                Lightbar::None
            },
        };
        self.last
    }
}

/// One verified input/feedback owner. This is currently used only by the
/// attach=false loopback. The exact standard input report is independent of
/// preview feedback; this object cannot open, rebind or write physical HID.
pub struct FlydigiPreviewSession {
    input: DsInput,
    fusion: FlydigiNativeFusion,
    epoch: u64,
    last_input: Option<Instant>,
    input_floor: Option<Instant>,
    discard_first_exchange: bool,
    // A successful, explicitly disarmed neutral exchange is required after
    // startup/revocation, not merely a neutral report prepared by observe().
    neutral_pending: bool,
    terminal: bool,
}
impl FlydigiPreviewSession {
    const TTL: Duration = Duration::from_millis(120);

    pub fn new(epoch: u64, now: Instant) -> Self {
        Self {
            input: DsInput::default(),
            fusion: FlydigiNativeFusion::new(epoch, now),
            epoch,
            last_input: None,
            input_floor: None,
            discard_first_exchange: false,
            neutral_pending: true,
            terminal: false,
        }
    }

    pub fn active(&self, now: Instant) -> bool {
        !self.terminal
            && !self.neutral_pending
            && self.last_input.is_some_and(|at| {
                now.checked_duration_since(at)
                    .is_some_and(|age| age < Self::TTL)
            })
    }

    fn disarm_feedback(feedback: &mut Feedback) {
        *feedback = Feedback::default();
        feedback.gate(false);
    }

    fn revoke(&mut self, now: Instant, feedback: &mut Feedback) {
        let floor = self.last_input.map_or(now, |last| last.max(now));
        self.input.disconnect(now);
        self.last_input = None;
        self.input_floor = Some(self.input_floor.map_or(floor, |old| old.max(floor)));
        self.neutral_pending = true;
        self.fusion.suspend(now);
        self.discard_first_exchange = false;
        Self::disarm_feedback(feedback);
    }

    fn expire(&mut self, now: Instant, feedback: &mut Feedback) {
        if self.last_input.is_some() && !self.active(now) {
            self.revoke(now, feedback);
        }
    }

    pub fn observe(
        &mut self,
        sample: FlydigiSample,
        now: Instant,
        feedback: &mut Feedback,
    ) -> Report {
        self.expire(now, feedback);
        if !self.terminal {
            match sample {
                FlydigiSample::Disconnected => self.stop(now, feedback),
                FlydigiSample::Stale if !self.neutral_pending => self.revoke(now, feedback),
                FlydigiSample::Frame { decoded, arrived }
                    if !self.neutral_pending
                        && now
                            .checked_duration_since(arrived)
                            .is_some_and(|age| age < Self::TTL)
                        && self.input_floor.is_none_or(|floor| arrived > floor)
                        && self.last_input.is_none_or(|last| arrived > last) =>
                {
                    // Feedback received while input is waiting/unowned cannot
                    // become eligible merely because a fresh input arrived.
                    if self.last_input.is_none() {
                        // Keep the actual Viiper gate disarmed until its
                        // flush exchange. Discard all first-exchange roles,
                        // not just the trigger latch, before publishing.
                        Self::disarm_feedback(feedback);
                        self.discard_first_exchange = true;
                        // Both first activation and recovery get a new
                        // feedback floor, without resetting PCM high-water.
                        self.fusion.begin_input(now);
                    }
                    self.input.accept(decoded, arrived, now);
                    self.last_input = Some(arrived);
                }
                _ => {}
            }
        }
        self.input.sample(now, Self::TTL).report()
    }

    /// Recheck immediately before submitting to Viiper, rather than relying
    /// on an earlier provider observation.
    pub fn exchange_report(&mut self, now: Instant, feedback: &mut Feedback) -> (Report, bool) {
        self.expire(now, feedback);
        if self.active(now) {
            (self.input.sample(now, Self::TTL).report(), true)
        } else {
            (Self::neutral_report(), false)
        }
    }

    pub fn needs_neutral(&self) -> bool {
        self.neutral_pending
    }

    /// Confirm precisely the successful exchange; a failure is terminal.
    /// In particular, an armed report which expires during I/O cannot serve
    /// as the disarmed neutral barrier, even if its bytes happened to be zero.
    pub fn exchange_complete(
        &mut self,
        report: &Report,
        armed: bool,
        now: Instant,
        succeeded: bool,
        feedback: &mut Feedback,
    ) -> bool {
        if !succeeded {
            self.stop(now, feedback);
            return false;
        }
        self.expire(now, feedback);
        if self.neutral_pending && !armed && *report == Self::neutral_report() {
            self.neutral_pending = false;
            // Reports acquired before/during the neutral exchange cannot
            // trigger the subsequent arm; require a later observation.
            self.input.disconnect(now);
            self.input_floor = Some(self.input_floor.map_or(now, |old| old.max(now)));
            Self::disarm_feedback(feedback);
            return true;
        }
        false
    }

    /// Call only after a successful bridge exchange (or a pure fixture of it).
    pub fn feedback(
        &mut self,
        now: Instant,
        feedback: &mut Feedback,
        supplement: Option<Supplement>,
    ) -> Preview {
        // The bridge exchange can itself outlast the last valid input. Always
        // recheck before publishing a preview, including authoritative zero.
        self.expire(now, feedback);
        if !self.active(now) {
            Self::disarm_feedback(feedback);
            return Preview::zero();
        }
        if self.discard_first_exchange {
            // Caller has successfully completed the actual exchange (and,
            // if needed, its pre-arm flush). Nothing from that initial batch
            // may escape the neutral boundary; retain the clean armed parser.
            self.discard_first_exchange = false;
            *feedback = Feedback::default();
            return Preview::zero();
        }
        self.fusion
            .mix(self.epoch, &feedback.flydigi_sources(now), supplement, now)
    }

    pub fn stop(&mut self, now: Instant, feedback: &mut Feedback) {
        if !self.terminal {
            self.terminal = true;
            self.revoke(now, feedback);
        }
        // Explicit stop is idempotent. There is no future owner to rearm.
        Self::disarm_feedback(feedback);
    }

    pub fn neutral_report() -> Report {
        Pad::default().report()
    }
}

/// Fake output owner captures exact independent semantic roles for regression.
/// Mechanical is only a preview. Never pass fake commands to real HID.
#[cfg(test)]
#[derive(Default)]
struct FakeOwner {
    grips: [u8; 2],
    force: [Option<ForceIntent>; 2],
}
#[cfg(test)]
impl FakeOwner {
    fn apply(&mut self, p: Preview) {
        self.grips = p.grips;
        self.force = p.force;
    }
    fn stop(&mut self) {
        self.apply(Preview::zero());
    }
}
pub(crate) fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = vec![kind];
    f.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    f.extend(payload);
    f
}
pub(crate) fn hid(l: u8, r: u8, wall: bool) -> Vec<u8> {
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
pub(crate) fn pcm(seq: u32, l: i16, r: i16) -> Vec<u8> {
    let mut p = [0u8; 64];
    p[..4].copy_from_slice(&seq.to_le_bytes());
    for pair in p[4..36].as_chunks_mut::<4>().0 {
        pair[..2].copy_from_slice(&l.to_le_bytes());
        pair[2..].copy_from_slice(&r.to_le_bytes());
    }
    p[36..].fill(255);
    frame(3, &p)
}
pub(crate) fn energy(l: u16, r: u16) -> Vec<u8> {
    let mut p = [0; 16];
    p[4..6].copy_from_slice(&l.to_le_bytes());
    p[6..8].copy_from_slice(&r.to_le_bytes());
    frame(2, &p)
}
/// Independent pure regression; the production self-test uses the same
/// actual input/feedback lifecycle in the attach=false loopback instead.
#[cfg(test)]
fn software_feedback_selftest() -> Result<(), &'static str> {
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

    fn light(rgb: [u8; 3], flags: u8) -> Vec<u8> {
        let mut p = [0; 30];
        p[1] = flags;
        p[27..30].copy_from_slice(&rgb);
        frame(1, &p)
    }

    fn sample(stage: u8, arrived: Instant) -> FlydigiSample {
        FlydigiSample::Frame {
            decoded: crate::flydigi_ds::decode_v2_fresh(
                &crate::flydigi_ds_ipc::script_frame(stage),
                true,
            )
            .unwrap(),
            arrived,
        }
    }

    #[test]
    fn integrated_owner_revokes_stale_input_feedback_and_never_revives_terminal() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut feedback = Feedback::default();
        let mut session = FlydigiPreviewSession::new(7, t);
        let neutral = FlydigiPreviewSession::neutral_report();

        assert!(feedback.accept(&hid(255, 255, true), at(0)));
        assert!(feedback.accept(&light([1, 2, 3], 4), at(0)));
        assert_eq!(
            session.observe(FlydigiSample::NoFrame, at(1), &mut feedback),
            neutral
        );
        assert_eq!(
            session.feedback(at(1), &mut feedback, None),
            Preview::zero()
        );
        assert!(session.exchange_complete(&neutral, false, at(1), true, &mut feedback));
        assert_ne!(
            session.observe(sample(2, at(10)), at(10), &mut feedback),
            neutral
        );
        assert_eq!(
            session.feedback(at(10), &mut feedback, None),
            Preview::zero()
        );

        assert!(feedback.accept(&hid(255, 255, true), at(11)));
        assert!(feedback.accept(&energy(3000, 9000), at(11)));
        assert!(feedback.accept(&pcm(1, 0, 0), at(11)));
        assert!(feedback.accept(&light([17, 83, 151], 4), at(11)));
        let p = session.feedback(at(11), &mut feedback, None);
        assert_eq!(p.source, Source::RearPcm);
        assert_eq!(p.grips, [0; 2]);
        assert_eq!(
            p.force[0],
            Some(ForceIntent {
                stroke: 42,
                resistance: 51
            })
        );
        assert_eq!(p.lightbar, Lightbar::Rgb(17, 83, 151));
        assert!(feedback.accept(&pcm(2, 16384, -8192), at(12)));
        assert_eq!(
            session.feedback(at(12), &mut feedback, None).grips,
            [32, 16]
        );

        // A bridge exchange may finish at the exact input deadline even when
        // no new NoFrame observation was made; this must already be zero.
        assert!(feedback.accept(&hid(255, 255, true), at(130)));
        assert_eq!(
            session.feedback(at(130), &mut feedback, None),
            Preview::zero()
        );
        assert_eq!(
            session.observe(FlydigiSample::NoFrame, at(131), &mut feedback),
            neutral
        );
        assert!(session.exchange_complete(&neutral, false, at(131), true, &mut feedback));
        assert!(feedback.accept(&pcm(3, 32767, 32767), at(132)));
        assert!(feedback.accept(&light([255; 3], 4), at(132)));

        // A delayed observation predating the neutralization can't rearm it.
        assert_eq!(
            session.observe(sample(2, at(129)), at(134), &mut feedback),
            neutral
        );
        assert_ne!(
            session.observe(sample(3, at(140)), at(140), &mut feedback),
            neutral
        );
        // Simulate Viiper consuming an old batch during the first armed
        // exchange. It can still contain rumble/color, so discard the whole
        // batch (not just the old trigger slot).
        feedback.gate(true);
        assert!(feedback.needs_flush());
        assert!(feedback.accept(&hid(255, 255, true), at(140)));
        assert!(feedback.accept(&light([255; 3], 4), at(140)));
        feedback.finish_batch();
        assert_eq!(
            session.feedback(at(140), &mut feedback, None),
            Preview::zero()
        );
        let waiting_supplement = Supplement {
            epoch: 7,
            at: at(135),
            pair: [65535; 2],
        };
        assert_ne!(
            session.observe(sample(3, at(196)), at(196), &mut feedback),
            neutral
        );
        assert_eq!(
            session.feedback(at(196), &mut feedback, Some(waiting_supplement)),
            Preview::zero()
        );

        // Same owner, resumed input; don't reset the accepted PCM high-water
        // even though the underlying ASB parser can reset its stream.
        assert!(feedback.accept(&pcm(2, 16384, -8192), at(197)));
        assert_eq!(
            session.feedback(at(197), &mut feedback, None),
            Preview::zero()
        );
        assert!(feedback.accept(&pcm(4, 0, 16384), at(198)));
        assert!(feedback.accept(&light([0; 3], 4), at(198)));
        let p = session.feedback(at(198), &mut feedback, None);
        assert_eq!(p.grips, [0, 32]);
        assert_eq!(p.force, [None; 2]);
        assert_eq!(p.lightbar, Lightbar::Rgb(0, 0, 0));
        assert!(feedback.accept(&light([0; 3], 8), at(199)));
        assert_eq!(
            session.feedback(at(199), &mut feedback, None).lightbar,
            Lightbar::Released
        );

        assert_eq!(
            session.observe(FlydigiSample::Disconnected, at(200), &mut feedback),
            neutral
        );
        assert!(feedback.accept(&pcm(5, 32767, 32767), at(201)));
        assert!(feedback.accept(&light([1, 2, 3], 4), at(201)));
        assert_eq!(
            session.observe(sample(1, at(202)), at(202), &mut feedback),
            neutral
        );
        assert_eq!(
            session.feedback(at(202), &mut feedback, None),
            Preview::zero()
        );
        session.stop(at(203), &mut feedback);
        assert_eq!(
            session.observe(sample(1, at(204)), at(204), &mut feedback),
            neutral
        );
    }

    #[test]
    fn explicit_provider_stale_revokes_fresh_held_input_until_neutral_ack() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut session = FlydigiPreviewSession::new(7, t);
        let mut feedback = Feedback::default();
        let neutral = FlydigiPreviewSession::neutral_report();
        assert!(session.exchange_complete(&neutral, false, at(1), true, &mut feedback));
        let old = session.observe(sample(2, at(10)), at(10), &mut feedback);
        assert_ne!(old, neutral);
        assert!(session.active(at(20))); // Far below the ordinary 120ms TTL.
        assert_eq!(
            session.observe(FlydigiSample::Stale, at(20), &mut feedback),
            neutral
        );
        assert!(session.needs_neutral());
        assert_eq!(
            session.feedback(at(20), &mut feedback, None),
            Preview::zero()
        );
        assert_eq!(
            session.observe(sample(3, at(21)), at(21), &mut feedback),
            neutral
        );
        assert!(session.exchange_complete(&neutral, false, at(22), true, &mut feedback));
        assert_eq!(
            session.observe(sample(3, at(21)), at(23), &mut feedback),
            neutral
        );
        assert_ne!(
            session.observe(sample(3, at(24)), at(24), &mut feedback),
            neutral
        );
        assert!(session.active(at(24)));
        assert_eq!(
            session.observe(FlydigiSample::Disconnected, at(25), &mut feedback),
            neutral
        );
        assert!(session.exchange_complete(&neutral, false, at(26), true, &mut feedback));
        assert_eq!(
            session.observe(sample(2, at(27)), at(27), &mut feedback),
            neutral
        );
    }

    #[test]
    fn exchange_expiry_requires_confirmed_disarmed_neutral_before_again_arming() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let neutral = FlydigiPreviewSession::neutral_report();
        let mut session = FlydigiPreviewSession::new(17, t);
        let mut feedback = Feedback::default();
        // Initial neutral exchange is also a real barrier, not assumed based
        // on a cache initialized to neutral.
        assert_eq!(
            session.observe(sample(2, at(1)), at(1), &mut feedback),
            neutral
        );
        assert!(session.needs_neutral());
        let (report, armed) = session.exchange_report(at(1), &mut feedback);
        assert!(!armed);
        assert!(session.exchange_complete(&report, armed, at(2), true, &mut feedback));
        assert_eq!(
            session.observe(sample(2, at(2)), at(3), &mut feedback),
            neutral
        );
        let old = session.observe(sample(2, at(4)), at(4), &mut feedback);
        assert_ne!(old, neutral);
        let (report, armed) = session.exchange_report(at(123), &mut feedback);
        assert_eq!(report, old);
        assert!(armed);
        // The previous nonneutral ASB submission itself outlasted the
        // 120ms TTL. Viiper.last_input still equals old until neutral ACK.
        let mut last_submitted = report;
        assert!(!session.exchange_complete(&report, armed, at(124), true, &mut feedback));
        assert!(session.needs_neutral());
        assert_eq!(
            session.feedback(at(124), &mut feedback, None),
            Preview::zero()
        );
        assert_eq!(last_submitted, old);

        // A new fresh frame immediately after the delayed exchange must not
        // arm the gate while last_input still contains the old held report.
        assert_eq!(
            session.observe(sample(3, at(125)), at(125), &mut feedback),
            neutral
        );
        let (report, armed) = session.exchange_report(at(125), &mut feedback);
        assert_eq!(report, neutral);
        assert!(!armed);
        // No confirmation / wrong exchange can't satisfy the barrier.
        assert!(!session.exchange_complete(&old, false, at(126), true, &mut feedback));
        assert!(!session.exchange_complete(&neutral, true, at(126), true, &mut feedback));
        assert_eq!(
            session.observe(sample(3, at(127)), at(127), &mut feedback),
            neutral
        );
        assert!(session.needs_neutral());
        last_submitted = report;
        assert!(session.exchange_complete(&report, armed, at(130), true, &mut feedback));
        assert!(!session.needs_neutral());
        assert_eq!(
            session.observe(sample(3, at(129)), at(131), &mut feedback),
            neutral
        );
        let new = session.observe(sample(3, at(132)), at(132), &mut feedback);
        assert_ne!(new, neutral);
        assert_ne!(new, old);
        assert_eq!(
            last_submitted, neutral,
            "the next Viiper pre-arm flush is neutral"
        );
        let (report, armed) = session.exchange_report(at(132), &mut feedback);
        assert!(armed);
        assert_eq!(report, new);

        // Even if the next neutral attempt fails, no further input can
        // revive this owner. A later successful neutral only cleans up.
        assert!(!session.exchange_complete(&report, armed, at(252), true, &mut feedback));
        assert!(session.needs_neutral());
        let (report, armed) = session.exchange_report(at(253), &mut feedback);
        assert_eq!(report, neutral);
        assert!(!armed);
        assert!(!session.exchange_complete(&report, armed, at(255), false, &mut feedback));
        assert_eq!(
            session.observe(sample(2, at(256)), at(256), &mut feedback),
            neutral
        );
        assert!(session.exchange_complete(&neutral, false, at(257), true, &mut feedback));
        assert_eq!(
            session.observe(sample(2, at(258)), at(258), &mut feedback),
            neutral
        );
        assert_eq!(
            session.feedback(at(258), &mut feedback, None),
            Preview::zero()
        );
    }

    #[test]
    fn initial_input_rejects_supplement_received_before_activation() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let neutral = FlydigiPreviewSession::neutral_report();
        let mut session = FlydigiPreviewSession::new(19, t);
        let mut feedback = Feedback::default();
        assert!(session.exchange_complete(&neutral, false, at(1), true, &mut feedback));
        let old = Supplement {
            epoch: 19,
            at: at(5),
            pair: [65535; 2],
        };
        let report = session.observe(sample(2, at(10)), at(10), &mut feedback);
        assert_ne!(report, neutral);
        assert!(!session.exchange_complete(&report, true, at(10), true, &mut feedback));
        assert_eq!(
            session.feedback(at(10), &mut feedback, None),
            Preview::zero()
        );
        assert_eq!(
            session.feedback(at(11), &mut feedback, Some(old)),
            Preview::zero()
        );
        let fresh = Supplement {
            epoch: 19,
            at: at(12),
            pair: [65535, 0],
        };
        assert_eq!(
            session.feedback(at(12), &mut feedback, Some(fresh)).grips,
            [13, 0]
        );
    }

    #[test]
    fn source_change_requires_new_independent_role_stamps() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut feedback = Feedback::default();
        let mut c = FlydigiNativeFusion::new(9, t);
        assert!(feedback.accept(&pcm(1, 16384, 0), at(0)));
        assert_eq!(
            c.mix(9, &feedback.flydigi_sources(t), None, t).grips,
            [32, 0]
        );
        // Refresh static force and color while the prior PCM is still live.
        assert!(feedback.accept(&hid(255, 255, true), at(80)));
        assert!(feedback.accept(&light([8, 9, 10], 4), at(80)));
        assert!(feedback.accept(&energy(1000, 2000), at(80)));
        assert!(
            c.mix(9, &feedback.flydigi_sources(at(80)), None, at(80))
                .force[0]
                .is_some()
        );

        // PCM ages out; fresh fallback is still required after the zero.
        assert_eq!(
            c.mix(9, &feedback.flydigi_sources(at(120)), None, at(120)),
            Preview::zero()
        );
        let old_supp = Supplement {
            epoch: 9,
            at: at(110),
            pair: [65535; 2],
        };
        assert!(feedback.accept(&energy(1000, 2000), at(172)));
        let p = c.mix(
            9,
            &feedback.flydigi_sources(at(172)),
            Some(old_supp),
            at(172),
        );
        assert_eq!(p.source, Source::NativeEnergy);
        assert_eq!(p.grips, [1, 2]);
        assert_eq!(p.force, [None; 2], "new grip data must not renew old force");
        assert_eq!(
            p.lightbar,
            Lightbar::None,
            "old light cannot cross source barrier"
        );

        // Identical explicit color/request after the barrier is a new intent,
        // unlike simply reading the old latched color.
        assert!(feedback.accept(&hid(255, 255, true), at(173)));
        assert!(feedback.accept(&light([8, 9, 10], 4), at(173)));
        let p = c.mix(9, &feedback.flydigi_sources(at(173)), None, at(173));
        assert!(p.force[0].is_some());
        assert_eq!(p.lightbar, Lightbar::Rgb(8, 9, 10));
    }

    #[test]
    fn complex_mechanical_modes_are_never_flattened_to_static_wall() {
        let t = Instant::now();
        let mut feedback = Feedback::default();
        let mut c = FlydigiNativeFusion::new(4, t);
        let left = |kind| {
            let mut p = [0; 30];
            p[0] = 8;
            p[16..22].copy_from_slice(&[kind, 0x05, 0x00, 0x41, 0x03, 0]);
            frame(1, &p)
        };
        // Non-contiguous variable force, resistance interpretation from
        // other zone styles, bow, legacy vibration and unknown.
        for (i, kind) in [0x21, 0x22, 2, 6, 0x77].into_iter().enumerate() {
            let now = t + Duration::from_millis(i as u64);
            assert!(feedback.accept(&left(kind), now));
            let p = c.mix(4, &feedback.flydigi_sources(now), None, now);
            assert_eq!(p.grips, [0; 2]);
            assert_eq!(p.force, [None; 2], "kind {kind:02x}");
            assert_eq!(p.unsupported_force, [Some(kind), None]);
        }
        let now = t + Duration::from_millis(10);
        assert!(feedback.accept(&left(5), now));
        let p = c.mix(4, &feedback.flydigi_sources(now), None, now);
        assert_eq!(p.force, [None; 2]);
        assert_eq!(
            p.unsupported_force, [None; 2],
            "explicit off clears unsupported state"
        );
    }
}
