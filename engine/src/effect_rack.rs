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
        Some(Self { nodes })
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

#[derive(Default)]
pub struct Bank {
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
    }

    pub fn step(&mut self, rack: &Rack, inputs: [f32; COUNT]) {
        let mut out = [0f32; 4];
        for ((env, node), source) in self.envelopes.iter_mut().zip(rack.nodes).zip(inputs) {
            if node.enabled {
                let value = env.step(node, source);
                out[node.target] = out[node.target].max(value);
            }
        }
        self.output = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            bank.step(&rack, [1.; COUNT]);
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
