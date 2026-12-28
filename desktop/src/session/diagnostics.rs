// SPDX-License-Identifier: GPL-3.0-only
//! Opt-in layered diagnostics (`session.diagnosticsV1`). Off by default; when
//! disabled nothing is buffered, written or added to the session status.
use super::*;
use std::collections::VecDeque;

pub(super) const WINDOW_MS: u64 = 30_000;
const BUCKET_MS: u64 = 250;
const MAX_BUCKETS: usize = (WINDOW_MS / BUCKET_MS) as usize;
const MAX_EDGES: usize = 256;
const LAYERS: [&str; 11] = [
    "audioIn",
    "dspOut",
    "gatedOut",
    "scheduled",
    "writeOk",
    "felt",
    "physical",
    "mapped",
    "submitted",
    "virtualObserved",
    "gameAction",
];

#[derive(Clone)]
struct Bucket {
    start_ms: u64,
    counts: [u32; LAYERS.len()],
    failures: [u32; LAYERS.len()],
}

pub(super) fn enabled() -> bool {
    matches!(env::var("BT_HAPTICS_DIAGNOSTICS").as_deref(), Ok("1"))
}

fn is_edge(result: &str) -> bool {
    matches!(
        result,
        "success"
            | "ready"
            | "endpoint"
            | "reconnect"
            | "stop"
            | "error"
            | "rise"
            | "change"
            | "release"
            | "unconfirmed"
            | "closed"
            | "retry"
            | "forza-on"
            | "forza-off"
            | "dialogue-unavailable"
            | "warning"
            | "rate-zero"
            | "lost"
            | "dropped"
            | "failed"
            | "pulse-budget"
            | "bridge-ready"
    )
}

fn is_failure(result: &str) -> bool {
    matches!(
        result,
        "error" | "unconfirmed" | "lost" | "dropped" | "failed"
    )
}

// Results that prove an observed stage. Neutral edge results (for example
// rate-zero or a released trigger) never mark a layer as successfully observed.
fn is_success(result: &str) -> bool {
    matches!(
        result,
        "sample"
            | "success"
            | "ready"
            | "endpoint"
            | "reconnect"
            | "rise"
            | "change"
            | "forza-on"
            | "forza-off"
            | "dialogue-unavailable"
    )
}

const INPUT: [(&str, &str); 4] = [
    ("physical", "change"),
    ("mapped", "change"),
    ("submitted", "success"),
    ("submitted", "error"),
];

pub(super) struct Diagnostics {
    input_edges: [u32; 4],
    input_detailed: bool,
    fallback_writes: u32,
    enabled: bool,
    run_id: String,
    start: Instant,
    seq: u64,
    dropped: u64,
    buckets: VecDeque<Bucket>,
    edges: VecDeque<Value>,
    bridge_policy: Option<Value>,
    bridge_effective: Option<Value>,
    bridge_reject: Option<Value>,
    bridge_engine: Option<Value>,
    bridge_interval: Option<Value>,
    bridge_exit: Option<Value>,
    bridge_first_failure: Option<Value>,
    bridge_last_failure: Option<Value>,
    bridge_failures: u32,
}

impl Diagnostics {
    pub fn new(run_id: &str, enabled: bool) -> Self {
        Self {
            input_edges: [0; 4],
            input_detailed: false,
            fallback_writes: 0,
            enabled,
            run_id: run_id.to_owned(),
            start: Instant::now(),
            seq: 0,
            dropped: 0,
            buckets: VecDeque::new(),
            edges: VecDeque::new(),
            bridge_policy: None,
            bridge_effective: None,
            bridge_reject: None,
            bridge_engine: None,
            bridge_interval: None,
            bridge_exit: None,
            bridge_first_failure: None,
            bridge_last_failure: None,
            bridge_failures: 0,
        }
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    // Clear transient buffers on stop, reconnect and session end while keeping
    // the run id and monotonic sequence so a later snapshot cannot look older.
    pub fn reset(&mut self) {
        self.buckets.clear();
        self.edges.clear();
        self.dropped = 0;
        self.input_edges = [0; 4];
        self.input_detailed = false;
        self.fallback_writes = 0;
    }
    // A batch represents many frames but contributes at most one event.
    fn batch(&mut self, layer: &str, result: &str, reason: Option<&str>, n: u32) {
        if n == 0 || !self.enabled {
            return;
        }
        self.record("bridge", layer, None, None, result, reason);
        if let Some(bucket) = self.buckets.back_mut()
            && let Some(index) = LAYERS.iter().position(|name| *name == layer)
        {
            let totals = if is_failure(result) {
                &mut bucket.failures
            } else {
                &mut bucket.counts
            };
            totals[index] = totals[index].saturating_add(n - 1);
        }
    }
    pub fn input_edge(&mut self, index: usize, reason: &str) {
        self.input_detailed = true;
        self.input_edges[index] = self.input_edges[index].saturating_add(1);
        let (layer, result) = INPUT[index];
        self.record("bridge", layer, None, None, result, Some(reason));
    }
    pub fn input_rate(&mut self, writes: u32) {
        if !self.input_detailed {
            self.fallback_writes = writes;
            if writes > 0 {
                self.batch("submitted", "sample", None, writes);
            } else {
                self.record(
                    "bridge",
                    "submitted",
                    None,
                    None,
                    "rate-zero",
                    Some("no_virtual_writes"),
                );
            }
        }
    }
    pub fn input_summary(&mut self, totals: [u32; 4]) {
        self.input_detailed = true;
        let mut seen = std::mem::take(&mut self.input_edges);
        seen[2] = seen[2].saturating_add(std::mem::take(&mut self.fallback_writes));
        for (i, (layer, _)) in INPUT.iter().enumerate() {
            let n = totals[i].saturating_sub(seen[i]);
            if i == 3 {
                self.batch(layer, "error", Some("input_send_error"), n);
            } else {
                self.batch(layer, "sample", None, n);
            }
        }
        let [raw, map, ok, err] = totals;
        self.batch(
            "mapped",
            "lost",
            Some(if map == 0 { "map=0" } else { "missing_mapping" }),
            raw.saturating_sub(map),
        );
        self.batch(
            "submitted",
            "lost",
            Some(if ok == 0 {
                "send_ok=0"
            } else {
                "missing_submission"
            }),
            map.saturating_sub(ok).saturating_sub(err),
        );
    }
    pub fn record(
        &mut self,
        source: &str,
        layer: &str,
        side: Option<&str>,
        mode: Option<i64>,
        result: &str,
        reason: Option<&str>,
    ) {
        if !self.enabled {
            return;
        }
        let Some(index) = LAYERS.iter().position(|name| *name == layer) else {
            return;
        };
        let t_ms = self.start.elapsed().as_millis() as u64;
        self.seq = self.seq.wrapping_add(1);
        let start_ms = t_ms / BUCKET_MS * BUCKET_MS;
        if self
            .buckets
            .back()
            .is_none_or(|bucket| bucket.start_ms != start_ms)
        {
            self.buckets.push_back(Bucket {
                start_ms,
                counts: [0; LAYERS.len()],
                failures: [0; LAYERS.len()],
            });
            while self
                .buckets
                .front()
                .is_some_and(|bucket| start_ms.saturating_sub(bucket.start_ms) >= WINDOW_MS)
            {
                self.buckets.pop_front();
            }
            while self.buckets.len() > MAX_BUCKETS {
                self.buckets.pop_front();
            }
        }
        let failure = is_failure(result);
        if let Some(bucket) = self.buckets.back_mut() {
            if failure {
                bucket.failures[index] = bucket.failures[index].saturating_add(1);
            } else if is_success(result) {
                bucket.counts[index] = bucket.counts[index].saturating_add(1);
            }
        }
        if is_edge(result) {
            if self.edges.len() >= MAX_EDGES {
                self.edges.pop_front();
                self.dropped = self.dropped.saturating_add(1);
            }
            self.edges.push_back(json!({
                "runId": self.run_id,
                "seq": self.seq,
                "tMonoMs": t_ms,
                "source": source,
                "layer": layer,
                "side": side,
                "mode": mode,
                "result": result,
                "reason": reason,
            }));
        }
    }
    pub fn bridge_line(&mut self, key: &str, args: &str) {
        if !self.enabled {
            return;
        }
        let mut fields = serde_json::Map::new();
        for token in args.split_whitespace() {
            let Some((name, value)) = token.split_once('=') else {
                continue;
            };
            if name.is_empty()
                || name.len() > 32
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                || value.is_empty()
                || value.len() > 128
                || !value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b",.:_-".contains(&byte))
            {
                continue;
            }
            fields.insert(name.to_owned(), json!(value));
        }
        let fields = Value::Object(fields);
        match key {
            "BRIDGE_POLICY" => self.bridge_policy = Some(fields),
            "BRIDGE_EFFECTIVE" => self.bridge_effective = Some(fields),
            "BRIDGE_REJECT" => self.bridge_reject = Some(fields),
            "BRIDGE_ENGINE" => self.bridge_engine = Some(fields),
            "BRIDGE_DIAG" => self.bridge_interval = Some(fields),
            "BRIDGE_EXIT" => self.bridge_exit = Some(fields),
            "BRIDGE_FAIL" if fields.get("code").is_some() => {
                self.bridge_failures = self.bridge_failures.saturating_add(1);
                if self.bridge_first_failure.is_none() {
                    self.bridge_first_failure = Some(fields.clone());
                }
                self.bridge_last_failure = Some(fields);
            }
            _ => {}
        }
    }
    pub fn snapshot(&self) -> Value {
        if !self.enabled {
            return Value::Null;
        }
        let now_ms = self.start.elapsed().as_millis() as u64;
        let mut totals = [0u64; LAYERS.len()];
        let mut failed = [0u64; LAYERS.len()];
        let buckets: Vec<Value> = self
            .buckets
            .iter()
            .filter(|bucket| now_ms.saturating_sub(bucket.start_ms) < WINDOW_MS)
            .map(|bucket| {
                let mut object = serde_json::Map::new();
                object.insert("startMs".into(), json!(bucket.start_ms));
                for (i, name) in LAYERS.iter().enumerate() {
                    totals[i] += u64::from(bucket.counts[i]);
                    failed[i] += u64::from(bucket.failures[i]);
                    if bucket.counts[i] > 0 {
                        object.insert((*name).into(), json!(bucket.counts[i]));
                    }
                }
                let failures: serde_json::Map<String, Value> = LAYERS
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| bucket.failures[*i] > 0)
                    .map(|(i, name)| ((*name).to_string(), json!(bucket.failures[i])))
                    .collect();
                if !failures.is_empty() {
                    object.insert("failures".into(), Value::Object(failures));
                }
                Value::Object(object)
            })
            .collect();
        let mut layers = serde_json::Map::new();
        for (i, name) in LAYERS.iter().enumerate() {
            layers.insert(
                (*name).into(),
                json!({
                    "count": totals[i],
                    "failed": failed[i],
                    "state": if failed[i] > 0 { "failed" } else if totals[i] > 0 { "observed" } else { "pending" },
                }),
            );
        }
        json!({
            "version": 1,
            "runId": self.run_id,
            "windowMs": WINDOW_MS,
            "bucketMs": BUCKET_MS,
            "tMonoMs": now_ms,
            "seq": self.seq,
            "dropped": self.dropped,
            "buckets": buckets,
            "edges": self.edges.iter().filter(|edge| now_ms.saturating_sub(edge["tMonoMs"].as_u64().unwrap_or_default()) < WINDOW_MS).cloned().collect::<Vec<_>>(),
            "layers": layers,
            "bridge": {
                "policy": self.bridge_policy.clone(),
                "effective": self.bridge_effective.clone(),
                "reject": self.bridge_reject.clone(),
                "engine": self.bridge_engine.clone(),
                "lastInterval": self.bridge_interval.clone(),
                "exit": self.bridge_exit.clone(),
                "firstFailure": self.bridge_first_failure.clone(),
                "lastFailure": self.bridge_last_failure.clone(),
                "failures": self.bridge_failures,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_diagnostics_store_nothing() {
        let mut d = Diagnostics::new("run-off", false);
        d.record("engine", "audioIn", None, None, "ready", None);
        assert!(d.snapshot().is_null());
        d.reset();
        assert_eq!(d.seq, 0);
    }

    #[test]
    fn events_aggregate_into_buckets_with_bounded_edges_and_dropped_count() {
        let mut d = Diagnostics::new("run-1", true);
        for i in 0..(MAX_EDGES + 10) {
            d.record(
                "engine",
                "gatedOut",
                Some("L"),
                Some(i as i64),
                "rise",
                None,
            );
        }
        d.record("bridge", "mapped", None, None, "sample", None);
        let snap = d.snapshot();
        assert_eq!(snap["version"], 1);
        assert_eq!(snap["runId"], "run-1");
        assert_eq!(snap["dropped"], 10);
        assert_eq!(snap["edges"].as_array().unwrap().len(), MAX_EDGES);
        let last = snap["edges"].as_array().unwrap().last().unwrap();
        assert_eq!(last["runId"], "run-1");
        assert_eq!(last["source"], "engine");
        assert_eq!(last["layer"], "gatedOut");
        assert_eq!(last["side"], "L");
        assert!(last["reason"].is_null());
        assert!(last["tMonoMs"].is_u64());
        assert_eq!(
            snap["layers"]["gatedOut"]["count"],
            json!((MAX_EDGES + 10) as u64)
        );
        assert_eq!(snap["layers"]["gatedOut"]["state"], "observed");
        assert_eq!(snap["layers"]["mapped"]["state"], "observed");
        assert_eq!(snap["layers"]["felt"]["state"], "pending");
        let total: u64 = snap["buckets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["gatedOut"].as_u64().unwrap_or(0))
            .sum();
        assert_eq!(total, (MAX_EDGES + 10) as u64);
    }

    #[test]
    fn reset_clears_transient_state_but_not_identity() {
        let mut d = Diagnostics::new("run-2", true);
        d.record("engine", "audioIn", None, None, "ready", None);
        let before = d.snapshot();
        assert!(!before["edges"].as_array().unwrap().is_empty());
        d.reset();
        let after = d.snapshot();
        assert_eq!(after["runId"], "run-2");
        assert_eq!(after["seq"], before["seq"]);
        assert!(after["edges"].as_array().unwrap().is_empty());
        assert!(after["buckets"].as_array().unwrap().is_empty());
        assert_eq!(after["layers"]["audioIn"]["state"], "pending");
    }

    #[test]
    fn failures_are_not_counted_as_observed_success() {
        let mut d = Diagnostics::new("run-fail", true);
        d.record(
            "engine",
            "writeOk",
            None,
            None,
            "rate-zero",
            Some("output_rate_zero"),
        );
        let snap = d.snapshot();
        assert_eq!(snap["layers"]["writeOk"]["state"], "pending");
        assert_eq!(snap["layers"]["writeOk"]["count"], 0);
        assert_eq!(snap["layers"]["writeOk"]["failed"], 0);
        assert_eq!(snap["edges"][0]["result"], "rate-zero");
        d.record(
            "engine",
            "writeOk",
            None,
            None,
            "unconfirmed",
            Some("clear_unconfirmed"),
        );
        let snap = d.snapshot();
        assert_eq!(snap["layers"]["writeOk"]["state"], "failed");
        assert_eq!(snap["layers"]["writeOk"]["count"], 0);
        assert_eq!(snap["layers"]["writeOk"]["failed"], 1);
        d.record("engine", "writeOk", None, None, "sample", None);
        let snap = d.snapshot();
        assert_eq!(snap["layers"]["writeOk"]["state"], "failed");
        assert_eq!(snap["layers"]["writeOk"]["count"], 1);
        assert_eq!(snap["layers"]["writeOk"]["failed"], 1);
        d.reset();
        let snap = d.snapshot();
        assert_eq!(snap["layers"]["writeOk"]["state"], "pending");
        assert_eq!(snap["layers"]["writeOk"]["failed"], 0);
    }

    #[test]
    fn r5_bridge_diagnostics_keep_policy_first_failure_and_exit_summary() {
        let mut d = Diagnostics::new("run-bridge", true);
        d.bridge_line("BRIDGE_POLICY", "v1 pid=5174 policy=S6 p1=0 isolate=0");
        d.bridge_line(
            "BRIDGE_EFFECTIVE",
            "v1 touch=1 motion=1 game_triggers=1 owns_bit=1",
        );
        d.bridge_line("BRIDGE_REJECT", "v1 reason=r4_p1_closed");
        d.bridge_line("BRIDGE_ENGINE", "v1 pid=5174 policy=S6 p1=0 dry_run=0");
        d.bridge_line(
            "BRIDGE_DIAG",
            "v1 frames_total=10 source=game game_owns=1 target=1,2,3,4,5,6 cmds_interval=76:0,16:1,56:0,35:0 writes_interval=1 audio_samples_total=2",
        );
        d.bridge_line("BRIDGE_FAIL", "v1 code=hid_write_error");
        d.bridge_line("BRIDGE_FAIL", "v1 code=stale_feedback");
        d.bridge_line("BRIDGE_FAIL", r"v1 C:\Users\secret\file");
        d.bridge_line(
            "BRIDGE_EXIT",
            "v1 frames_total=10 source=game target=1,2,3,4,5,6 cmds_total=76:0,16:1,56:0,35:0 writes_total=1 audio_samples_total=2",
        );
        let snap = d.snapshot();
        assert_eq!(snap["bridge"]["policy"]["pid"], "5174");
        assert_eq!(snap["bridge"]["effective"]["game_triggers"], "1");
        assert_eq!(snap["bridge"]["reject"]["reason"], "r4_p1_closed");
        assert_eq!(snap["bridge"]["engine"]["policy"], "S6");
        assert_eq!(snap["bridge"]["lastInterval"]["writes_interval"], "1");
        assert_eq!(snap["bridge"]["exit"]["writes_total"], "1");
        assert_eq!(snap["bridge"]["failures"], 2);
        assert_eq!(snap["bridge"]["firstFailure"]["code"], "hid_write_error");
        assert_eq!(snap["bridge"]["lastFailure"]["code"], "stale_feedback");
        assert!(!snap.to_string().contains("secret"));
        d.reset();
        let reset = d.snapshot();
        assert_eq!(reset["bridge"]["policy"]["pid"], "5174");
        assert_eq!(reset["bridge"]["failures"], 2);
        assert_eq!(reset["bridge"]["exit"]["writes_total"], "1");

        let mut off = Diagnostics::new("run-off", false);
        off.bridge_line("BRIDGE_FAIL", "v1 code=hid_write_error");
        assert!(off.snapshot().is_null());
    }
}
