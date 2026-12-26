// SPDX-License-Identifier: GPL-3.0-only
//! Shared by the settings store and the input bridge. The bridge constructs one
//! filter per physical stick. All curve setup and JSON work happens at startup.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Trigger {
    inner: i32,
    limit: i32,
    curve: String,
}
impl Default for Trigger {
    fn default() -> Self {
        Self {
            inner: 0,
            limit: 100,
            curve: "linear".into(),
        }
    }
}
impl Trigger {
    fn apply(&self, raw: u8) -> u8 {
        let t = ((raw as f64 * (100. / 255.) - self.inner as f64) / (100 - self.inner) as f64)
            .clamp(0., 1.);
        let v = match self.curve.as_str() {
            "exp" => t * t,
            "quick" => t * (2. - t),
            _ => t,
        };
        (v * self.limit as f64 * 255. / 100.).round_ties_even() as u8
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Stick {
    enabled: bool,
    axial: bool,
    inner: i32,
    outer: i32,
    anti: i32,
    limit: i32,
    quarter: i32,
    middle: i32,
    upper: i32,
    smoothing: i32,
    scale_x: i32,
    scale_y: i32,
    curve: String,
    dynamic: bool,
    cutoff: i32,
    beta: i32,
    point1: Option<i32>,
    point3: Option<i32>,
    point5: Option<i32>,
    point7: Option<i32>,
    right: Option<Box<Stick>>,
    lt: Option<Trigger>,
    rt: Option<Trigger>,
}
impl Default for Stick {
    fn default() -> Self {
        Self {
            enabled: false,
            axial: false,
            inner: 0,
            outer: 0,
            anti: 0,
            limit: 100,
            quarter: 25,
            middle: 50,
            upper: 75,
            smoothing: 0,
            scale_x: 100,
            scale_y: 100,
            curve: "pchip".into(),
            dynamic: false,
            cutoff: 15,
            beta: 6,
            point1: None,
            point3: None,
            point5: None,
            point7: None,
            right: None,
            lt: None,
            rt: None,
        }
    }
}

impl Stick {
    pub(super) fn normalize(&mut self) {
        self.inner = self.inner.clamp(0, 40);
        self.outer = self.outer.clamp(0, 40);
        self.limit = self.limit.clamp(15, 100);
        self.anti = self.anti.clamp(0, 30.min(self.limit - 1));
        self.middle = self.middle.clamp(0, 100);
        self.quarter = self.quarter.clamp(0, self.middle);
        self.upper = self.upper.clamp(self.middle, 100);
        self.smoothing = self.smoothing.clamp(0, 100);
        self.scale_x = self.scale_x.clamp(25, 200);
        self.scale_y = self.scale_y.clamp(25, 200);
        self.cutoff = self.cutoff.clamp(5, 100);
        self.beta = self.beta.clamp(0, 30);
        if !matches!(self.curve.as_str(), "linear" | "exp" | "s" | "pchip") {
            self.curve = "pchip".into();
        }
        self.point1 = self.point1.map(|y| y.clamp(0, self.quarter));
        self.point3 = self.point3.map(|y| y.clamp(self.quarter, self.middle));
        self.point5 = self.point5.map(|y| y.clamp(self.middle, self.upper));
        self.point7 = self.point7.map(|y| y.clamp(self.upper, 100));
        if let Some(right) = &mut self.right {
            right.enabled = self.enabled;
            right.right = None;
            right.lt = None;
            right.rt = None;
            right.normalize();
        }
        for trigger in [&mut self.lt, &mut self.rt].into_iter().flatten() {
            trigger.inner = trigger.inner.clamp(0, 40);
            trigger.limit = trigger.limit.clamp(15, 100);
            if !matches!(trigger.curve.as_str(), "exp" | "quick" | "linear") {
                trigger.curve = "linear".into();
            }
        }
    }
}

pub fn valid_sticks(v: &Value) -> bool {
    let Ok(mut s) = serde_json::from_value::<Stick>(v.clone()) else {
        return false;
    };
    let original = s.clone();
    s.normalize();
    s.enabled && s == original
}

struct Knot {
    x: f64,
    y: f64,
    slope: f64,
}

fn knots(s: &Stick) -> Vec<Knot> {
    let ys = [
        Some(0),
        s.point1,
        Some(s.quarter),
        s.point3,
        Some(s.middle),
        s.point5,
        Some(s.upper),
        s.point7,
        Some(100),
    ];
    let mut knots: Vec<_> = ys
        .into_iter()
        .enumerate()
        .filter_map(|(i, y)| {
            Some(Knot {
                x: i as f64,
                y: y? as f64,
                slope: 0.,
            })
        })
        .collect();
    // Weighted harmonic mean of adjacent secants preserves monotonicity even
    // when only some of the optional half-segments have been supplied.
    let last = knots.len() - 1;
    for i in 0..=last {
        let (a, b, c) = match i {
            0 => (0, 1, 2),
            n if n == last => (n, n - 1, n - 2),
            n => (n - 1, n, n + 1),
        };
        let l = knots[b].x - knots[a].x;
        let r = knots[c].x - knots[b].x;
        let d = (knots[b].y - knots[a].y) / l;
        let f = (knots[c].y - knots[b].y) / r;
        knots[i].slope = if i == 0 || i == last {
            (((2. * l + r) * d - l * f) / (l + r)).max(0.)
        } else if d * f == 0. {
            0.
        } else {
            3. * (l + r) / ((l + 2. * r) / d + (2. * l + r) / f)
        };
    }
    knots
}

#[derive(Default)]
struct Axis {
    raw: Option<f64>,
    speed: f64,
    last: f64,
}
impl Axis {
    fn step(&mut self, value: f64, dt: f64, s: &Stick) -> i16 {
        let mut alpha = 1.;
        match self.raw.replace(value) {
            Some(prev) if value != 0. && dt > 0. && dt < 0.1 => {
                if s.dynamic {
                    let weight = |hz: f64| 1. / (1. + 1. / (std::f64::consts::TAU * hz * dt));
                    self.speed += weight(1.) * ((value - prev) / dt - self.speed);
                    alpha = weight(s.cutoff as f64 / 10. + s.beta as f64 * self.speed.abs());
                } else if s.smoothing > 0 {
                    alpha = 1. - (-dt * 1000. / s.smoothing as f64).exp();
                }
            }
            _ => self.speed = 0.,
        }
        self.last = if alpha == 1. {
            value
        } else {
            self.last + alpha * (value - self.last)
        };
        (self.last.clamp(-1., 1.) * if self.last < 0. { 32768. } else { 32767. }).round_ties_even()
            as i16
    }
}

pub struct StickFilter {
    cfg: Stick,
    knots: Vec<Knot>,
    x: Axis,
    y: Axis,
}
impl StickFilter {
    pub fn new(v: &Value) -> Self {
        let mut cfg: Stick = serde_json::from_value(v.clone()).unwrap_or_default();
        cfg.normalize();
        Self {
            knots: knots(&cfg),
            cfg,
            x: Axis::default(),
            y: Axis::default(),
        }
    }
    fn response(&self, raw: f64) -> f64 {
        let s = &self.cfg;
        if !raw.is_finite() || raw <= s.inner as f64 / 100. {
            return 0.;
        }
        let t = ((100. * raw - s.inner as f64) / (100 - s.inner - s.outer) as f64).min(1.);
        let curve = match s.curve.as_str() {
            "linear" => t,
            "exp" => t * t,
            "s" => t * t * (3. - 2. * t),
            _ => {
                let pos = t * 8.;
                let i = self.knots.partition_point(|k| k.x < pos).max(1);
                let a = &self.knots[i - 1];
                let b = &self.knots[i];
                let h = b.x - a.x;
                let u = (pos - a.x) / h;
                let v = 1. - u;
                ((1. + 2. * u) * v * v * a.y
                    + u * v * v * h * a.slope
                    + (1. + 2. * v) * u * u * b.y
                    - u * u * v * h * b.slope)
                    / 100.
            }
        };
        (s.anti as f64 + (s.limit - s.anti) as f64 * curve.clamp(0., 1.)) / 100.
    }
    pub fn apply(&mut self, x: i16, y: i16, seconds: f64) -> (i16, i16) {
        let s = &self.cfg;
        if !s.enabled {
            return (x, y);
        }
        let unit = |v: i16| v as f64 / if v < 0 { 32768. } else { 32767. };
        let x = unit(x) * (s.scale_x as f64 / 100.);
        let y = unit(y) * (s.scale_y as f64 / 100.);
        let (x, y) = if s.axial {
            (
                self.response(x.abs()).copysign(x),
                self.response(y.abs()).copysign(y),
            )
        } else {
            let len = (x * x + y * y).sqrt();
            let scale = if len == 0. {
                0.
            } else {
                self.response(len) / len
            };
            (x * scale, y * scale)
        };
        (self.x.step(x, seconds, s), self.y.step(y, seconds, s))
    }
    pub fn triggers(&self, lt: u8, rt: u8) -> (u8, u8) {
        if !self.cfg.enabled {
            return (lt, rt);
        }
        (
            self.cfg.lt.as_ref().map_or(lt, |t| t.apply(lt)),
            self.cfg.rt.as_ref().map_or(rt, |t| t.apply(rt)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn uneven_knots_and_one_euro_match_shared_input_vector() {
        let mut f = StickFilter::new(
            &json!({"enabled":true,"axial":true,"quarter":10,"middle":32,
            "upper":65,"point3":23,"point7":86,"dynamic":true}),
        );
        let input = [0, 3200, 5000, 9000, 20000, 25500, 0, 1000];
        assert_eq!(
            input.map(|x| f.apply(x, 0, 0.01).0),
            [0, 78, 298, 1240, 8148, 17090, 0, 6]
        );
    }

    #[test]
    fn all_knot_combinations_remain_monotonic() {
        for curve in ["linear", "exp", "s", "pchip"] {
            for mask in 0..16 {
                let knot = |bit, y| if mask & bit == 0 { None } else { Some(y) };
                let f = StickFilter::new(
                    &json!({"enabled":true,"curve":curve,"quarter":15,"middle":42,
                    "upper":98,"point1":knot(1,10),"point3":knot(2,10),"point5":knot(4,94),"point7":knot(8,100)}),
                );
                let mut last = 0.;
                for i in 0..=1000 {
                    let v = f.response(i as f64 / 1000.);
                    assert!((last - 1e-12..=1.).contains(&v));
                    last = v;
                }
                assert_eq!(last, 1.);
                if curve == "pchip" && mask & 4 != 0 {
                    assert_eq!(f.response(0.625), 0.94);
                }
            }
        }
    }

    #[test]
    fn filter_releases_center_and_resets_after_pause() {
        let mut f = StickFilter::new(&json!({"enabled":true,"axial":true,"dynamic":true}));
        f.apply(0, 0, 0.01);
        let (x, y) = f.apply(32767, 3277, 0.01);
        assert!(x as f64 / 32767. > y as f64 / 3277.);
        assert_eq!(f.apply(0, 3277, 0.01).0, 0);
        assert_eq!(f.apply(4000, -1000, 0.2), (4000, -1000));
        assert_eq!(f.apply(2000, 5000, f64::NAN), (2000, 5000));
        let mut f = StickFilter::new(&json!({"enabled":true,"inner":10,"smoothing":40}));
        f.apply(0, 0, 0.01);
        assert!((7000..=7500).contains(&f.apply(32767, 0, 0.01).0));
        assert_eq!(f.apply(50, 0, 0.01).0, 0);
        assert_eq!(f.apply(i16::MIN, 0, 0.2).0, i16::MIN);
    }

    #[test]
    fn trigger_curves_are_opt_in_and_independent() {
        let cfg = json!({"enabled":true,"lt":{"inner":10,"limit":70,"curve":"exp"},"rt":{"curve":"quick"}});
        let on = StickFilter::new(&cfg);
        let mut off = StickFilter::new(&Value::Null);
        assert_eq!(off.apply(i16::MIN, i16::MAX, 0.01), (i16::MIN, i16::MAX));
        for raw in 0..=255 {
            assert_eq!(off.triggers(raw, raw), (raw, raw));
            assert_eq!(Trigger::default().apply(raw), raw);
            let (l, r) = on.triggers(raw, raw);
            assert!(l <= raw.min(179) && r >= raw);
        }
        assert_eq!(on.triggers(25, 255), (0, 255));
    }
}
