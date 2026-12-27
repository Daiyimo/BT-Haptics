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
}
