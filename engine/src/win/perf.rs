// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
use std::time::Duration;

const LIMITS: [u64; 18] = [
    50,
    100,
    200,
    400,
    800,
    1_000,
    2_000,
    4_000,
    6_000,
    8_000,
    10_000,
    12_000,
    16_000,
    20_000,
    25_000,
    32_000,
    45_000,
    u64::MAX,
];

#[derive(Default)]
pub(super) struct Timing {
    buckets: [u64; LIMITS.len()],
    count: u64,
    max_us: u64,
}
impl Timing {
    pub(super) fn add(&mut self, elapsed: Duration) {
        let micros = elapsed.as_micros().min(u64::MAX as u128) as u64;
        let index = LIMITS.partition_point(|limit| *limit < micros);
        self.buckets[index] += 1;
        self.count += 1;
        self.max_us = self.max_us.max(micros);
    }

    fn quantile(&self, percentage: u64) -> u64 {
        let rank = (self.count * percentage).div_ceil(100);
        let mut seen = 0;
        for (i, count) in self.buckets.iter().enumerate() {
            seen += count;
            if seen >= rank {
                return LIMITS[i].min(self.max_us);
            }
        }
        self.max_us
    }

    pub(super) fn emit(&mut self, label: &str) {
        if self.count == 0 {
            return;
        }
        telemetry!(
            "PERF {label} count={} p50_le_us={} p95_le_us={} p99_le_us={} max_us={}",
            self.count,
            self.quantile(50),
            self.quantile(95),
            self.quantile(99),
            self.max_us
        );
        *self = Self::default();
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_buckets_use_upper_bounds_and_reset() {
        let mut timing = Timing::default();
        timing.add(Duration::from_micros(49));
        assert_eq!(timing.quantile(50), 49);
        timing.add(Duration::from_micros(51));
        assert_eq!(timing.quantile(50), 50);
        assert_eq!(timing.quantile(95), 51);
        assert_eq!(timing.max_us, 51);
        timing.add(Duration::from_micros(50_000));
        assert_eq!(timing.quantile(99), 50_000);
        assert_eq!(timing.quantile(100), 50_000);
        timing.emit("unit");
        // Deliver the test diagnostic before the named case exits, so an
        // actual child-process stream regression can inspect stderr.
        crate::win::report::flush();
        assert_eq!(timing.count, 0);
        assert_eq!(timing.max_us, 0);
    }

    #[test]
    fn timing_saturates_large_durations() {
        let mut timing = Timing::default();
        timing.add(Duration::from_secs(60));
        assert_eq!(timing.quantile(50), 60_000_000);
    }
}
