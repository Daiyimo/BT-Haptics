// SPDX-License-Identifier: GPL-3.0-only
//! Optional adaptive-only effects. All timing is in ~2.5 ms audio blocks.
pub const COUNT: usize = 10;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Node {
    enabled: bool,
    target: usize,
    gain: u8,
    sensitivity: u8,
    threshold: u8,
    priority: u8,
    attack: u16,
    hold: u16,
    release: u16,
    cooldown: u16,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rack {
    nodes: [Node; COUNT],
    mix: Option<Mix>,
}

impl Rack {
    pub fn decode(data: &[u8]) -> Option<Self> {
        if data.get(..4)? != (-70701i32).to_le_bytes() || data.len() < 16 + 16 * COUNT {
            return None;
        }
        let nodes = std::array::from_fn(|i| {
            let n = &data[16 + i * 16..];
            let blocks = |j: usize, max: u16| {
                (u16::from_le_bytes([n[j], n[j + 1]]).min(max) * 2).div_ceil(5)
            };
            Node {
                enabled: n[0] == 1,
                target: if i == 5 { 3 } else { usize::from(n[1].min(2)) },
                gain: n[2].min(100),
                sensitivity: n[3].clamp(10, 250),
                threshold: n[4].min(100),
                priority: n[5].min(100),
                attack: blocks(6, 100),
                hold: blocks(8, 200),
                release: blocks(10, 500),
                cooldown: blocks(12, 500),
            }
        });
        let mix = (data[4] == 1).then(|| Mix {
            duck: data[5].min(100),
            knee: data[6].clamp(40, 100),
            fatigue: data[7].min(85),
            recovery: u16::from_le_bytes([data[8], data[9]]).clamp(30, 1500),
        });
        Some(Self { nodes, mix })
    }
}

#[derive(Default)]
struct Envelope {
    value: f32,
    hold: u16,
    cooldown: u16,
    decay: f32,
    active: bool,
    accepted: bool,
}

impl Envelope {
    fn step(&mut self, node: Node, input: f32) -> f32 {
        self.cooldown = self.cooldown.saturating_sub(1);
        let threshold = f32::from(node.threshold) / 100.;
        let active = input > threshold;
        if active && !self.active {
            self.accepted = self.cooldown == 0;
            if self.accepted {
                self.cooldown = node.cooldown;
            }
        }
        self.active = active;
        let target = if active && self.accepted {
            ((input - threshold) / (1. - threshold) * f32::from(node.sensitivity) / 100.).min(1.)
                * f32::from(node.gain)
                / 100.
        } else {
            0.
        };
        if target > 0. && target >= self.value {
            self.value = if node.attack == 0 {
                target
            } else {
                (self.value + target / f32::from(node.attack)).min(target)
            };
            self.hold = node.hold;
            self.decay = self.value / f32::from(node.release.max(1));
        } else if self.hold > 0 {
            self.hold -= 1;
        } else {
            self.value = if node.release == 0 {
                target
            } else {
                target.max(self.value - self.decay)
            };
        }
        self.value
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Mix {
    duck: u8,
    recovery: u16,
    knee: u8,
    fatigue: u8,
}

impl Mix {
    fn limit(&self, level: f32) -> f32 {
        let knee = f32::from(self.knee) / 100.;
        if level <= knee {
            return level;
        }
        let rest = 1. - knee;
        knee + rest * (level - knee) / (rest + level - knee)
    }
}

#[derive(Default)]
struct Load {
    duck: [f32; COUNT],
    burden: [f32; 4],
}

impl Load {
    fn mix(&mut self, rack: &Rack, mix: Mix, values: [f32; COUNT], active: [bool; 4]) -> [f32; 4] {
        // Per side: only stronger-priority voices can duck a contribution.
        // A released priority must not keep ducking a peer at the same priority.
        let mut sum = [0f32; 4];
        let mut peak = [0f32; 4];
        let mut leader = 0;
        for (n, v) in rack.nodes.iter().zip(values) {
            if active[n.target] && v > 0. {
                leader = leader.max(n.priority);
            }
        }
        for (i, (node, value)) in rack.nodes.iter().zip(values).enumerate() {
            let pressure = if node.priority < leader {
                rack.nodes
                    .iter()
                    .zip(values)
                    .filter(|(n, _)| active[n.target] && n.priority > node.priority)
                    .map(|(_, v)| v)
                    .fold(0f32, f32::max)
            } else {
                0.
            };
            let fade = 2.5 / f32::from(mix.recovery.max(1));
            self.duck[i] = (self.duck[i] - fade).max(pressure);
            let x = value * (1. - self.duck[i] * f32::from(mix.duck) / 100.);
            sum[node.target] += x;
            peak[node.target] = peak[node.target].max(x);
        }
        std::array::from_fn(|i| {
            // Overlapping copies of the same onset must not multiply its level.
            let level = mix.limit(peak[i] + (sum[i] - peak[i]) * 0.35);
            let target = (sum[i] * 1.5).min(1.);
            self.burden[i] += (target - self.burden[i])
                * if target > self.burden[i] {
                    0.00125
                } else {
                    0.0025
                };
            let accumulated = ((self.burden[i] - 0.1) / 0.9).clamp(0., 1.);
            level * (1. - accumulated * f32::from(mix.fatigue) / 100.)
        })
    }
}

#[derive(Default)]
pub struct Bank {
    load: Load,
    envelopes: [Envelope; COUNT],
    pub output: [f32; 4],
}

impl Bank {
    pub fn release(&mut self) {
        // Silence always wins over hold/release, but must not shorten cooldown.
        for env in &mut self.envelopes {
            *env = Envelope {
                cooldown: env.cooldown,
                ..Default::default()
            };
        }
        self.output = [0.; 4];
        self.load.duck = [0.; COUNT];
    }

    pub fn step(&mut self, rack: &Rack, inputs: [f32; COUNT], active: [bool; 4]) {
        let mut out = [0f32; 4];
        let mut values = [0.; COUNT];
        for (i, ((env, node), source)) in self
            .envelopes
            .iter_mut()
            .zip(rack.nodes)
            .zip(inputs)
            .enumerate()
        {
            if node.enabled {
                let value = env.step(node, source);
                values[i] = value;
                out[node.target] = out[node.target].max(value);
            }
        }
        self.output = match rack.mix {
            Some(mix) => self.load.mix(rack, mix, values, active),
            None => out,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dynamic_header_and_soft_knee_are_bounded() {
        let mut bytes = [255u8; 196];
        bytes[..4].copy_from_slice(&(-70701i32).to_le_bytes());
        assert!(Rack::decode(&bytes).unwrap().mix.is_none());
        bytes[4] = 1;
        let mut mix = Rack::decode(&bytes).unwrap().mix.unwrap();
        assert_eq!(
            mix,
            Mix {
                duck: 100,
                knee: 100,
                recovery: 1500,
                fatigue: 85
            }
        );
        for knee in [40, 85, 100] {
            mix.knee = knee;
            let mut prev = 0.;
            for i in 0..=10000 {
                let x = i as f32 / 1000.;
                let y = mix.limit(x);
                assert!(y >= prev && y <= 1. && y - prev <= 0.0011);
                if i <= i32::from(knee) * 10 {
                    assert_eq!(x, y);
                }
                prev = y;
            }
        }
    }
    fn pair() -> Rack {
        let mut r = Rack {
            mix: Some(Mix {
                duck: 80,
                recovery: 100,
                knee: 85,
                fatigue: 50,
            }),
            ..Default::default()
        };
        r.nodes[0] = Node {
            enabled: true,
            gain: 100,
            sensitivity: 100,
            priority: 20,
            ..Default::default()
        };
        r.nodes[1] = Node {
            priority: 90,
            target: 1,
            ..r.nodes[0]
        };
        r
    }
    #[test]
    fn duck_only_active_higher_priority_and_recover_per_side() {
        let mut r = pair();
        let mut l = Bank::default();
        let mut v = [0.; COUNT];
        v[..2].copy_from_slice(&[0.5, 1.]);
        l.step(&r, v, [true; 4]);
        assert!((l.output[0] - 0.1).abs() < 0.001);
        let mut right = Bank::default();
        right.step(&r, v, [true, false, true, true]);
        assert_eq!(right.output[0], 0.5);
        v[1] = 0.;
        for _ in 0..41 {
            let prev = l.output[0];
            l.step(&r, v, [true; 4]);
            assert!((prev..=prev + 0.011).contains(&l.output[0]));
        }
        assert_eq!(l.output[0], 0.5);
        v[1] = 0.5;
        r.nodes[1].priority = 20;
        l.step(&r, v, [true; 4]);
        assert_eq!(l.output[..2], [0.5, 0.5]);
        r.nodes[1].target = 0;
        l.step(&r, v, [true; 4]);
        assert_eq!(l.output[0], 0.675);
        r.mix = None;
        l.step(&r, v, [true; 4]);
        assert_eq!(l.output[0], 0.5);
    }
    #[test]
    fn repeated_energy_reduces_level_and_silence_restores_it() {
        let r = pair();
        let mut b = Bank::default();
        let mut v = [0.; COUNT];
        v[0] = 0.8;
        b.step(&r, v, [true; 4]);
        assert_eq!(b.output[0], 0.8);
        for _ in 0..3200 {
            b.step(&r, v, [true; 4]);
        }
        assert!((0.4..0.42).contains(&b.output[0]));
        b.release();
        for _ in 0..1200 {
            b.step(&r, [0.; COUNT], [true; 4]);
        }
        assert_eq!(b.output, [0.; 4]);
        b.step(&r, v, [true; 4]);
        assert_eq!(b.output[0], 0.8);
    }

    #[test]
    fn independent_nodes_obey_wire_targets_and_silence() {
        let mut bytes = [0u8; 196];
        assert!(Rack::decode(&bytes).is_none());
        bytes[..4].copy_from_slice(&(-70701i32).to_le_bytes());
        for i in 0..COUNT {
            let j = 16 + 16 * i;
            bytes[j..j + 6].copy_from_slice(&[1, 1, 75, 100, 0, 80]);
            let rack = Rack::decode(&bytes).unwrap();
            let mut bank = Bank::default();
            bank.step(&rack, [1.; COUNT], [true; 4]);
            let mut expected = [0.; 4];
            expected[if i == 5 { 3 } else { 1 }] = 0.75;
            assert_eq!(bank.output, expected);
            bank.release();
            assert_eq!(bank.output, [0.; 4]);
            bytes[j] = 0;
        }
    }
    #[test]
    fn envelope_attack_hold_release_threshold_and_rearm() {
        let node = Node {
            gain: 100,
            sensitivity: 100,
            attack: 2,
            hold: 1,
            release: 2,
            cooldown: 7,
            threshold: 10,
            ..Default::default()
        };
        let mut e = Envelope::default();
        assert_eq!(
            [0.1, 1., 1., 0., 0., 1., 0., 0., 1.].map(|x| e.step(node, x)),
            [0., 0.5, 1., 1., 0.5, 0., 0., 0., 0.5]
        );
    }
}
