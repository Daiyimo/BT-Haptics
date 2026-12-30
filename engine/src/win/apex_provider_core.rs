// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Independently implemented public ApexAudio V1 (MIT, fc6a7af).
//! Pure validation and real timestamp-aligned host mix; never opens a game.
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
pub const RATE: u32 = 48000;
const MAX_GROUPS: usize = 2000;
const MAX_SELECTED: usize = 8;
const MAX_WINDOW: usize = 4800;
const BLOCK: usize = 480;
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub category: String,
    pub has_pcm: bool,
    #[serde(default)]
    pub contains_children: bool,
    #[serde(default)]
    pub name_source: String,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub groups: bool,
    pub independent_pcm: bool,
    pub activity: bool,
    pub source_info: bool,
    pub whole_mix: bool,
    #[serde(default)]
    pub realtime_mix: bool,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterInfo {
    pub id: String,
    pub name: String,
    pub protocol_version: u32,
    pub capabilities: Capabilities,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterStatus {
    pub connected: bool,
    pub capturing: bool,
    pub detail: String,
    #[serde(default)]
    pub dropped_blocks: i64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Independent,
    Whole,
}
type R<T> = Result<T, &'static str>;
fn bounded(s: &str, n: usize) -> bool {
    !s.is_empty() && s.len() <= n && !s.chars().any(char::is_control)
}
pub struct GroupTable {
    groups: Vec<Group>,
    id: HashMap<String, usize>,
    parents: Vec<Option<usize>>,
}
impl GroupTable {
    pub fn new(groups: Vec<Group>) -> R<Self> {
        if groups.is_empty() || groups.len() > MAX_GROUPS {
            return Err("group count");
        }
        let mut id = HashMap::new();
        for (i, g) in groups.iter().enumerate() {
            if !bounded(&g.id, 128)
                || !bounded(&g.name, 1024)
                || g.category.len() > 128
                || g.name_source.len() > 128
                || id.insert(g.id.clone(), i).is_some()
            {
                return Err("duplicate/invalid group");
            }
        }
        let parents = groups
            .iter()
            .map(|g| {
                g.parent_id
                    .as_ref()
                    .map(|p| id.get(p).copied().ok_or("missing parent"))
                    .transpose()
            })
            .collect::<R<Vec<_>>>()?;
        for i in 0..groups.len() {
            let mut seen = HashSet::new();
            let mut n = Some(i);
            while let Some(k) = n {
                if !seen.insert(k) {
                    return Err("group cycle");
                }
                n = parents[k];
            }
        }
        Ok(Self {
            groups,
            id,
            parents,
        })
    }
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }
    pub fn select(&self, caps: &Capabilities, mode: Mode, ids: &[String]) -> R<Vec<usize>> {
        if ids.is_empty() || ids.len() > MAX_SELECTED {
            return Err("explicit group selection required");
        }
        let mut selected = HashSet::new();
        for id in ids {
            let index = *self.id.get(id).ok_or("unknown group")?;
            if !self.groups[index].has_pcm || !selected.insert(index) {
                return Err("non PCM/duplicate group");
            }
        }
        if mode == Mode::Whole {
            if !caps.whole_mix
                || self.groups.iter().filter(|g| g.has_pcm).count() != 1
                || selected.len() != 1
            {
                return Err("not an unambiguous whole mix");
            }
        } else if !caps.groups || !caps.independent_pcm {
            return Err("independent PCM capability unavailable");
        }
        let mut result: Vec<_> = selected
            .iter()
            .copied()
            .filter(|&i| {
                let mut p = self.parents[i];
                while let Some(j) = p {
                    if selected.contains(&j) && self.groups[j].contains_children {
                        return false;
                    }
                    p = self.parents[j]
                }
                true
            })
            .collect();
        result.sort_unstable();
        Ok(result)
    }
}
#[derive(Debug, Clone, Copy)]
pub struct AudioHeader {
    pub group: usize,
    pub frames: usize,
    pub tick: u64,
    pub seq: u64,
}
impl AudioHeader {
    pub fn parse(raw: &[u8]) -> R<Self> {
        if raw.len() != 40 {
            return Err("audio header size");
        }
        let u = |i| u32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
        let q = |i| i64::from_le_bytes(raw[i..i + 8].try_into().unwrap());
        let frames = u(16) as usize;
        let (tick, seq) = (q(24), q(32));
        if u(0) != 0x3150_4141
            || u(8) != RATE
            || u(12) != 2
            || u(20) != 1
            || !(1..=2048).contains(&frames)
            || tick < 0
            || seq < 0
        {
            return Err("audio header shape");
        }
        Ok(Self {
            group: u(4) as usize,
            frames,
            tick: tick as u64,
            seq: seq as u64,
        })
    }
    pub fn payload_bytes(self) -> usize {
        self.frames * 4
    }
}
#[derive(Debug, Default, Clone)]
pub struct MixStats {
    pub valid: u64,
    pub stale: u64,
    pub skipped_seq: u64,
    pub overlap: u64,
    pub received_groups: usize,
    pub emitted_blocks: u64,
}
pub struct Mixer {
    table: GroupTable,
    selected: HashSet<usize>,
    last_seq: Option<u64>,
    last_tick: Vec<Option<u64>>,
    last_end: Vec<u64>,
    current_pcm: Vec<Option<(u64, bool)>>,
    received: HashSet<usize>,
    samples: Vec<Option<(u64, [f32; 2])>>,
    freq: u64,
    playout_samples: u64,
    next: u64,
    started: u64,
    stats: MixStats,
    closed: bool,
}
impl Mixer {
    #[allow(dead_code)]
    pub fn new(table: GroupTable, selected: Vec<usize>, freq: u64, start: u64) -> R<Self> {
        Self::new_with_playout(table, selected, freq, start, 50)
    }
    pub fn new_with_playout(
        table: GroupTable,
        selected: Vec<usize>,
        freq: u64,
        start: u64,
        playout_ms: u32,
    ) -> R<Self> {
        if freq == 0
            || selected.is_empty()
            || selected.len() > MAX_SELECTED
            || selected.iter().any(|&i| i >= table.groups.len())
        {
            return Err("mix identity");
        }
        let n = table.groups.len();
        let frame = u64::try_from((start as u128 * RATE as u128).div_ceil(freq as u128))
            .map_err(|_| "QPC range")?;
        Ok(Self {
            table,
            selected: selected.into_iter().collect(),
            last_seq: None,
            last_tick: vec![None; n],
            last_end: vec![0; n],
            current_pcm: vec![None; n],
            received: HashSet::new(),
            samples: vec![None; MAX_WINDOW],
            freq,
            playout_samples: u64::from(playout_ms) * u64::from(RATE) / 1000,
            next: frame,
            started: start,
            stats: MixStats::default(),
            closed: false,
        })
    }
    pub fn stats(&self) -> &MixStats {
        &self.stats
    }
    /// Current PCM receipt by original source time, never by heartbeat.
    pub fn pcm_status(&self, now: u64) -> (usize, &'static str) {
        if self.closed {
            return (0, "expired");
        }
        let mut groups = 0;
        let mut audible = false;
        for &group in &self.selected {
            if let Some((tick, nonzero)) = self.current_pcm[group]
                && now
                    .checked_sub(tick)
                    .is_some_and(|age| age <= self.freq / 5)
            {
                groups += 1;
                audible |= nonzero;
            }
        }
        (
            groups,
            if groups == 0 {
                if self.received.is_empty() {
                    "waiting"
                } else {
                    "expired"
                }
            } else if audible {
                "active"
            } else {
                "silent"
            },
        )
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.samples.fill(None)
    }
    fn ingest_inner(&mut self, h: AudioHeader, payload: &[u8], now: u64) -> R<()> {
        if self.closed {
            return Err("closed epoch");
        }
        if h.group >= self.table.groups.len()
            || !self.table.groups[h.group].has_pcm
            || payload.len() != h.payload_bytes()
        {
            return Err("unknown/non PCM group or wrong payload");
        }
        if !self.selected.contains(&h.group) {
            return Err("unselected PCM group on audio pipe");
        }
        if let Some(last) = self.last_seq {
            if h.seq <= last {
                return Err("sequence replay");
            };
            self.stats.skipped_seq += h.seq - last - 1;
        }
        self.last_seq = Some(h.seq);
        if self.last_tick[h.group].is_some_and(|last| h.tick < last) {
            return Err("group QPC reversal");
        }
        self.last_tick[h.group] = Some(h.tick);
        let start = sample_at(h.tick, self.freq)?;
        let end = start.checked_add(h.frames as u64).ok_or("frame overflow")?;
        let current = sample_at(now, self.freq)?;
        if start > current.saturating_add(RATE as u64 / 200)
            || end > current.saturating_add(RATE as u64 / 200) + 2048
        {
            return Err("future audio");
        }
        if h.tick < self.started
            || current.saturating_sub(start) > MAX_WINDOW as u64
            || end <= self.next
        {
            self.stats.stale += 1;
            return Ok(());
        }
        let from = start.max(self.next).max(self.last_end[h.group]);
        if from > start {
            self.stats.overlap += 1
        }
        self.last_end[h.group] = self.last_end[h.group].max(end);
        let end = end.min(self.next.saturating_add(MAX_WINDOW as u64));
        if from >= end {
            return Ok(());
        }
        self.received.insert(h.group);
        self.stats.received_groups = self.received.len();
        let mut audible = false;
        for i in from..end {
            // Bound absolute look-ahead and history. Drop consumed range, never replay.
            let off = (i - start) as usize * 4;
            let l = i16::from_le_bytes(payload[off..off + 2].try_into().unwrap()) as f32 / 32768.;
            let r =
                i16::from_le_bytes(payload[off + 2..off + 4].try_into().unwrap()) as f32 / 32768.;
            audible |= l != 0. || r != 0.;
            let slot = &mut self.samples[(i % MAX_WINDOW as u64) as usize];
            if slot.is_none_or(|(tag, _)| tag != i) {
                *slot = Some((i, [0.; 2]));
            }
            let (_, dst) = slot.as_mut().unwrap();
            dst[0] += l;
            dst[1] += r;
        }
        self.current_pcm[h.group] = Some((h.tick, audible));
        self.stats.valid += 1;
        Ok(())
    }
    pub fn ingest(&mut self, h: AudioHeader, payload: &[u8], now: u64) -> R<()> {
        let r = self.ingest_inner(h, payload, now);
        if r.is_err() {
            self.close()
        }
        r
    }
    pub fn render_timed(&mut self, now: u64) -> R<Option<(u64, [[f32; 2]; BLOCK])>> {
        if self.closed {
            return Err("closed epoch");
        }
        let current = sample_at(now, self.freq)?;
        let deadline = current.saturating_sub(self.playout_samples);
        if deadline.saturating_sub(self.next) > MAX_WINDOW as u64 {
            self.next = deadline.saturating_sub(BLOCK as u64);
            self.samples.fill(None);
            self.stats.stale += 1;
        }
        if self.next.saturating_add(BLOCK as u64) > deadline {
            return Ok(None);
        }
        let start = self.next;
        let mut out = [[0.; 2]; BLOCK];
        let selected_count = self.selected.len();
        for (i, dst) in out.iter_mut().enumerate() {
            let index = self.next + i as u64;
            let slot = &mut self.samples[(index % MAX_WINDOW as u64) as usize];
            if let Some((_, s)) = slot.take().filter(|(tag, _)| *tag == index) {
                *dst = if selected_count <= 1 {
                    s.map(|x| x.clamp(-1., 1.))
                } else {
                    let headroom = 1.0 / (selected_count as f32).sqrt();
                    s.map(|x| (x * headroom).tanh())
                };
            }
        }
        self.next += BLOCK as u64;
        self.stats.emitted_blocks += 1;
        let tick = u64::try_from((start as u128 * self.freq as u128) / RATE as u128)
            .map_err(|_| "QPC range")?;
        Ok(Some((tick, out)))
    }

    #[cfg(test)]
    pub fn render(&mut self, now: u64) -> R<Option<[[f32; 2]; BLOCK]>> {
        Ok(self.render_timed(now)?.map(|(_, b)| b))
    }
}

fn sample_at(tick: u64, freq: u64) -> R<u64> {
    if freq == 0 {
        return Err("QPC frequency");
    }
    u64::try_from((tick as u128 * RATE as u128 + freq as u128 / 2) / freq as u128)
        .map_err(|_| "QPC range")
}
#[cfg(test)]
mod tests {
    use super::*;
    fn group(id: &str, parent: Option<&str>, contains_children: bool) -> Group {
        Group {
            id: id.into(),
            name: id.into(),
            parent_id: parent.map(str::to_owned),
            category: "fixture".into(),
            has_pcm: true,
            contains_children,
            name_source: "fixture".into(),
        }
    }
    fn caps() -> Capabilities {
        Capabilities {
            groups: true,
            independent_pcm: true,
            activity: false,
            source_info: false,
            whole_mix: false,
            realtime_mix: false,
        }
    }
    fn pcm(l: i16, r: i16, n: usize) -> Vec<u8> {
        let mut buf = Vec::new();
        for _ in 0..n {
            buf.extend(l.to_le_bytes());
            buf.extend(r.to_le_bytes())
        }
        buf
    }
    #[test]
    fn group_graph_parent_dedup_and_cycles() {
        let t = GroupTable::new(vec![
            group("root", None, true),
            group("L", Some("root"), false),
            group("R", None, false),
        ])
        .unwrap();
        assert_eq!(
            t.select(
                &caps(),
                Mode::Independent,
                &["root".into(), "L".into(), "R".into()]
            )
            .unwrap(),
            [0, 2]
        );
        assert!(
            t.select(&caps(), Mode::Independent, &["L".into(), "L".into()])
                .is_err()
        );
        assert!(
            GroupTable::new(vec![
                group("a", Some("b"), false),
                group("b", Some("a"), false)
            ])
            .is_err()
        );
        assert!(GroupTable::new(vec![group("a", Some("missing"), false)]).is_err());
    }
    #[test]
    fn same_tick_independent_groups_actual_mix_and_no_replay() {
        let t = GroupTable::new(vec![
            group("L", None, false),
            group("R", None, false),
            group("unselected", None, false),
        ])
        .unwrap();
        let mut m = Mixer::new(t, vec![0, 1], 48000, 10000).unwrap();
        m.ingest(
            AudioHeader {
                group: 0,
                frames: 480,
                tick: 10000,
                seq: 0,
            },
            &pcm(8192, 0, 480),
            10480,
        )
        .unwrap();
        m.ingest(
            AudioHeader {
                group: 1,
                frames: 480,
                tick: 10000,
                seq: 1,
            },
            &pcm(0, 16384, 480),
            10480,
        )
        .unwrap();
        let b = m.render(12880).unwrap().unwrap();
        assert!((b[0][0] - 0.175).abs() < 0.002);
        assert!((b[0][1] - 0.340).abs() < 0.002);
        assert!(
            b.iter()
                .all(|&s| (s[0] - b[0][0]).abs() < 0.0001 && (s[1] - b[0][1]).abs() < 0.0001)
        );
        let b = m.render(13360).unwrap().unwrap();
        assert!(b.iter().all(|&s| s == [0., 0.]));
        assert_eq!(m.stats().received_groups, 2);
        assert!(
            m.ingest(
                AudioHeader {
                    group: 0,
                    frames: 480,
                    tick: 10000,
                    seq: 1
                },
                &pcm(1, 1, 480),
                11920
            )
            .is_err()
        );
        assert!(m.render(13840).is_err());
    }
    #[test]
    fn independent_playout_keeps_full_2048_frame_block_and_rejects_unselected_or_over_limit() {
        let t = GroupTable::new(vec![
            group("L", None, false),
            group("R", None, false),
            group("unselected", None, false),
        ])
        .unwrap();
        let mut m = Mixer::new_with_playout(t, vec![0, 1], 48000, 10000, 50).unwrap();
        // Reproduce an actual consumer ticking before a maximum-size V1
        // packet can arrive: a 20ms playout has already discarded 960 frames.
        for elapsed_ms in 0..43 {
            assert!(m.render_timed(10000 + elapsed_ms * 48).unwrap().is_none());
        }
        m.ingest(
            AudioHeader {
                group: 0,
                frames: 2048,
                tick: 10000,
                seq: 0,
            },
            &pcm(8192, 0, 2048),
            12064,
        )
        .unwrap();
        let mut nonzero = 0usize;
        // Another independent group may arrive at the same original time but
        // later in the pipe. Both must appear in their correct stereo window.
        m.ingest(
            AudioHeader {
                group: 1,
                frames: 2048,
                tick: 10000,
                seq: 1,
            },
            &pcm(0, 16384, 2048),
            10000 + 49 * 48,
        )
        .unwrap();
        for elapsed_ms in 43..101 {
            while let Some((_, block)) = m.render_timed(10000 + elapsed_ms * 48).unwrap() {
                for sample in block {
                    if sample != [0., 0.] {
                        assert!((sample[0] - (0.25f32 / 2f32.sqrt()).tanh()).abs() < 1e-6);
                        assert!((sample[1] - (0.5f32 / 2f32.sqrt()).tanh()).abs() < 1e-6);
                        nonzero += 1;
                    }
                }
            }
        }
        assert_eq!(
            nonzero, 2048,
            "full block remains at the 50ms bounded playout"
        );
        let unselected = m.ingest(
            AudioHeader {
                group: 2,
                frames: 480,
                tick: 20000,
                seq: 2,
            },
            &pcm(0, 0, 480),
            30000,
        );
        assert!(unselected.is_err(), "non-subscribed PCM must fail closed");
        let many = (0..29)
            .map(|i| group(&format!("g{i}"), None, false))
            .collect();
        let table = GroupTable::new(many).unwrap();
        let ids: Vec<_> = (0..29).map(|i| format!("g{i}")).collect();
        assert!(table.select(&caps(), Mode::Independent, &ids).is_err());
        assert!(table.select(&caps(), Mode::Independent, &ids[..9]).is_err());
        assert_eq!(
            table
                .select(&caps(), Mode::Independent, &ids[..8])
                .unwrap()
                .len(),
            8
        );
    }

    #[test]
    fn duplicate_or_control_time_cannot_renew_live_pcm_status() {
        let t = GroupTable::new(vec![group("g", None, false)]).unwrap();
        let mut m = Mixer::new(t, vec![0], 48000, 10000).unwrap();
        assert_eq!(m.pcm_status(10000), (0, "waiting"));
        let h = AudioHeader {
            group: 0,
            frames: 480,
            tick: 10000,
            seq: 0,
        };
        m.ingest(h, &pcm(1, 0, 480), 10480).unwrap();
        assert_eq!(m.pcm_status(10480), (1, "active"));
        m.ingest(AudioHeader { seq: 1, ..h }, &pcm(0, 0, 480), 11000)
            .unwrap();
        assert_eq!(m.pcm_status(11000), (1, "active"));
        assert_eq!(m.pcm_status(20000), (0, "expired"));
        // A later actual silent packet is directly observed.
        m.ingest(
            AudioHeader {
                seq: 2,
                tick: 12000,
                ..h
            },
            &pcm(0, 0, 480),
            12480,
        )
        .unwrap();
        assert_eq!(m.pcm_status(12480), (1, "silent"));
    }
    #[test]
    fn eight_groups_bounded_soft_mix_and_single_group_preserved() {
        let table = || {
            GroupTable::new(
                (0..8)
                    .map(|i| group(&format!("g{i}"), None, false))
                    .collect(),
            )
            .unwrap()
        };
        let level = |input: i16| {
            let mut m = Mixer::new(table(), (0..8).collect(), 48000, 10000).unwrap();
            for i in 0..8 {
                m.ingest(
                    AudioHeader {
                        group: i,
                        frames: 480,
                        tick: 10000,
                        seq: i as u64,
                    },
                    &pcm(input, 0, 480),
                    10480,
                )
                .unwrap();
            }
            let b = m.render(12880).unwrap().unwrap();
            assert!(b.iter().all(|sample| sample[0] <= 1. && sample[1] == 0.));
            b[0][0]
        };
        assert!(level(19660) < level(24576));
        let mut m = Mixer::new(table(), vec![0], 48000, 10000).unwrap();
        m.ingest(
            AudioHeader {
                group: 0,
                frames: 480,
                tick: 10000,
                seq: 0,
            },
            &pcm(24576, -16384, 480),
            10480,
        )
        .unwrap();
        assert!(
            m.render(12880)
                .unwrap()
                .unwrap()
                .iter()
                .all(|s| *s == [0.75, -0.5])
        );
    }
}
