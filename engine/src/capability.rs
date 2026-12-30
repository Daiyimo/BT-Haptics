// SPDX-License-Identifier: GPL-3.0-only
//! Static DualSense bridge capability table shared by engine, padlink and desktop.
//! Only the standard library is used so the module can be included by every crate.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Six,
    Force,
    Rumble,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Policy {
    #[default]
    S6,
    F4,
    R4,
    G4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerKind {
    Force,
    Rumble,
    None,
}

impl TriggerKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Force => "force",
            Self::Rumble => "rumble",
            Self::None => "none",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    LeftShoulder,
    RightShoulder,
    LeftGrip,
    RightGrip,
    LeftTrigger,
    RightTrigger,
}

impl Position {
    pub const ALL: [Self; 6] = [
        Self::LeftShoulder,
        Self::RightShoulder,
        Self::LeftGrip,
        Self::RightGrip,
        Self::LeftTrigger,
        Self::RightTrigger,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::LeftShoulder => 0,
            Self::RightShoulder => 1,
            Self::LeftGrip => 2,
            Self::RightGrip => 3,
            Self::LeftTrigger => 4,
            Self::RightTrigger => 5,
        }
    }

    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::LeftShoulder),
            1 => Some(Self::RightShoulder),
            2 => Some(Self::LeftGrip),
            3 => Some(Self::RightGrip),
            4 => Some(Self::LeftTrigger),
            5 => Some(Self::RightTrigger),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectiveRoute {
    pub policy: Option<Policy>,
    pub direct: bool,
    pub channels: [bool; 6],
    pub report_mask: u8,
    pub trigger_kind: TriggerKind,
    pub shared_grip_report: bool,
    pub mechanical_resistance: bool,
    pub trigger_vibration: bool,
}

impl Policy {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::S6 => "S6",
            Self::F4 => "F4",
            Self::R4 => "R4",
            Self::G4 => "G4",
        }
    }

    pub const fn layout(self) -> Layout {
        match self {
            Self::S6 => Layout::Six,
            Self::F4 => Layout::Force,
            Self::R4 | Self::G4 => Layout::Rumble,
        }
    }

    pub const fn nominal_channels(self) -> u8 {
        match self {
            Self::S6 => 6,
            Self::F4 | Self::R4 | Self::G4 => 4,
        }
    }

    pub const fn trigger_kind(self) -> TriggerKind {
        match self {
            Self::S6 | Self::F4 => TriggerKind::Force,
            Self::R4 => TriggerKind::Rumble,
            Self::G4 => TriggerKind::None,
        }
    }

    pub const fn shoulders(self) -> bool {
        matches!(self, Self::S6)
    }

    pub const fn motion_capable(self) -> bool {
        matches!(self, Self::S6)
    }

    pub const fn isolation_capable(self) -> bool {
        matches!(self, Self::S6)
    }

    pub const fn game_force(self) -> bool {
        matches!(self, Self::S6 | Self::F4)
    }

    pub const fn game_pulse_candidate(self) -> bool {
        matches!(self, Self::R4)
    }

    pub const fn audio_triggers(self) -> bool {
        !matches!(self, Self::G4)
    }

    pub const fn allowed_opcodes(self) -> &'static [u8] {
        match self {
            Self::S6 => &[0x76, 0x16, 0x56, 0x35],
            Self::F4 => &[0x16, 0x56],
            Self::R4 | Self::G4 => &[0x16],
        }
    }

    pub fn allows_opcode(self, opcode: u8) -> bool {
        self.allowed_opcodes().contains(&opcode)
    }

    pub const fn report_slots(self) -> &'static [usize] {
        match self {
            Self::S6 => &[0, 1, 2, 3, 4],
            Self::F4 => &[2, 3, 4],
            Self::R4 | Self::G4 => &[2],
        }
    }

    pub const fn report_indices(self) -> std::ops::Range<usize> {
        match self {
            Self::S6 => 0..5,
            Self::F4 => 2..5,
            Self::R4 | Self::G4 => 2..3,
        }
    }

    pub const fn report_mask(self) -> u8 {
        match self {
            Self::S6 => 0b1_1111,
            Self::F4 => 0b1_1100,
            Self::R4 | Self::G4 => 0b0_0100,
        }
    }

    /// Model-level audio support for a named physical position. This does not
    /// include connection, session or profile ownership state.
    pub const fn supports(self, position: Position) -> bool {
        match position {
            Position::LeftShoulder | Position::RightShoulder => self.shoulders(),
            Position::LeftGrip | Position::RightGrip => true,
            Position::LeftTrigger | Position::RightTrigger => self.audio_triggers(),
        }
    }

    pub const fn supports_position(self, position: Position) -> bool {
        self.supports(position)
    }

    pub const fn supports_channel(self, channel: usize) -> bool {
        match Position::from_index(channel) {
            Some(position) => self.supports(position),
            None => false,
        }
    }

    /// Resolve the positions and native report ownership that may actually be
    /// written for a profile. `direct` means a verified native HID path exists.
    /// For R4, audio triggers share 0x16 with grips and are unavailable while
    /// the game owns the grip or the grip is disabled.
    pub const fn effective_route(
        self,
        direct: bool,
        audio_grip: bool,
        game_owns_grip: bool,
    ) -> EffectiveRoute {
        let shoulders = direct && self.shoulders();
        let grip = audio_grip && !game_owns_grip;
        let force = matches!(self, Self::S6 | Self::F4);
        let vibration = matches!(self, Self::R4);
        let triggers = direct && (force || vibration) && !(vibration && !grip);
        let report_mask = if !direct {
            0
        } else {
            match self {
                Self::S6 => {
                    (if shoulders { 0b0_0011 } else { 0 })
                        | (if grip { 0b0_0100 } else { 0 })
                        | (if triggers { 0b1_1000 } else { 0 })
                }
                Self::F4 => {
                    (if grip { 0b0_0100 } else { 0 }) | (if triggers { 0b1_1000 } else { 0 })
                }
                Self::R4 | Self::G4 => {
                    if grip {
                        0b0_0100
                    } else {
                        0
                    }
                }
            }
        };
        EffectiveRoute {
            policy: Some(self),
            direct,
            channels: [shoulders, shoulders, grip, grip, triggers, triggers],
            report_mask,
            trigger_kind: self.trigger_kind(),
            shared_grip_report: matches!(self, Self::R4),
            mechanical_resistance: force && triggers,
            trigger_vibration: vibration && triggers,
        }
    }
}

/// Conservative route for an unknown model or a non-native XInput fallback:
/// only the two grips can be edited/previewed, and no native report is owned.
pub const fn grip_only_route(audio_grip: bool, game_owns_grip: bool) -> EffectiveRoute {
    let grip = audio_grip && !game_owns_grip;
    EffectiveRoute {
        policy: None,
        direct: false,
        channels: [false, false, grip, grip, false, false],
        report_mask: 0,
        trigger_kind: TriggerKind::None,
        shared_grip_report: false,
        mechanical_resistance: false,
        trigger_vibration: false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capability {
    pub pid: u16,
    pub layout: Layout,
    pub policy: Policy,
}

impl Capability {
    pub const fn shoulders(self) -> bool {
        self.policy.shoulders()
    }
    pub const fn motion_capable(self) -> bool {
        self.policy.motion_capable()
    }
    pub const fn isolation_capable(self) -> bool {
        self.policy.isolation_capable()
    }
    pub const fn trigger_kind(self) -> TriggerKind {
        self.policy.trigger_kind()
    }
    pub const fn nominal_channels(self) -> u8 {
        self.policy.nominal_channels()
    }
    pub const fn game_force(self) -> bool {
        self.policy.game_force()
    }
    pub const fn game_pulse_candidate(self) -> bool {
        self.policy.game_pulse_candidate()
    }
    pub const fn game_pulse_enabled_by_default(self) -> bool {
        false
    }
    pub const fn audio_triggers(self) -> bool {
        self.policy.audio_triggers()
    }
    pub const fn allowed_opcodes(self) -> &'static [u8] {
        self.policy.allowed_opcodes()
    }
    pub fn allows_opcode(self, opcode: u8) -> bool {
        self.policy.allows_opcode(opcode)
    }
    pub const fn report_slots(self) -> &'static [usize] {
        self.policy.report_slots()
    }
    pub const fn report_indices(self) -> std::ops::Range<usize> {
        self.policy.report_indices()
    }
    pub const fn report_mask(self) -> u8 {
        self.policy.report_mask()
    }
    pub const fn supports(self, position: Position) -> bool {
        self.policy.supports(position)
    }
    pub const fn supports_position(self, position: Position) -> bool {
        self.policy.supports_position(position)
    }
    pub const fn supports_channel(self, channel: usize) -> bool {
        self.policy.supports_channel(channel)
    }
    pub const fn effective_route(
        self,
        direct: bool,
        audio_grip: bool,
        game_owns_grip: bool,
    ) -> EffectiveRoute {
        self.policy
            .effective_route(direct, audio_grip, game_owns_grip)
    }
}

pub const VID: u16 = 0x20bc;

/// PIDs whose P1 trigger-vibration emulation has passed hardware calibration.
/// Empty until an authorized per-model hardware test opens a PID.
pub const PULSE_EMULATION_OPEN: &[u16] = &[];

pub fn pulse_emulation_enabled(pid: u16) -> bool {
    PULSE_EMULATION_OPEN.contains(&pid)
}

macro_rules! table {
    ($($pid:literal => $layout:ident / $policy:ident),+ $(,)?) => {
        static TABLE: &[Capability] = &[
            $(Capability { pid: $pid, layout: Layout::$layout, policy: Policy::$policy }),+
        ];
    };
}

table! {
    0x5125 => Rumble / G4,
    0x5126 => Rumble / G4,
    0x5127 => Rumble / G4,
    0x5128 => Rumble / G4,
    0x512F => Force / F4,
    0x5130 => Force / F4,
    0x5133 => Rumble / R4,
    0x5134 => Rumble / R4,
    0x5145 => Rumble / G4,
    0x5146 => Rumble / G4,
    0x5149 => Rumble / R4,
    0x514A => Rumble / R4,
    0x5150 => Rumble / R4,
    0x5151 => Rumble / R4,
    0x5152 => Rumble / R4,
    0x5153 => Rumble / R4,
    0x5154 => Rumble / R4,
    0x5155 => Rumble / R4,
    0x5158 => Rumble / R4,
    0x5159 => Rumble / R4,
    0x515B => Rumble / R4,
    0x515C => Rumble / R4,
    0x515D => Rumble / R4,
    0x515E => Rumble / R4,
    0x515F => Force / F4,
    0x5160 => Force / F4,
    0x5163 => Rumble / R4,
    0x5164 => Rumble / R4,
    0x5165 => Rumble / R4,
    0x5166 => Rumble / R4,
    0x5169 => Rumble / R4,
    0x516A => Rumble / R4,
    0x516D => Force / F4,
    0x516E => Force / F4,
    0x516F => Rumble / R4,
    0x5170 => Rumble / R4,
    0x5173 => Six / S6,
    0x5174 => Six / S6,
    0x518A => Six / S6,
    0x518B => Six / S6,
    0x518C => Six / S6,
    0x518D => Six / S6,
    0x5190 => Rumble / R4,
    0x5191 => Rumble / R4,
    0x5194 => Rumble / R4,
    0x5195 => Rumble / R4,
    0x519B => Six / S6,
    0x519C => Six / S6,
    0x519D => Six / S6,
    0x519E => Six / S6,
}

pub fn lookup(pid: u16) -> Option<Capability> {
    TABLE
        .binary_search_by_key(&pid, |entry| entry.pid)
        .ok()
        .map(|index| TABLE[index])
}

pub fn capabilities() -> &'static [Capability] {
    TABLE
}

pub fn layout(pid: u16) -> Option<Layout> {
    lookup(pid).map(|entry| entry.layout)
}

pub fn policy(pid: u16) -> Option<Policy> {
    lookup(pid).map(|entry| entry.policy)
}

/// Parse exactly four ASCII hexadecimal digits, ignoring case.
pub fn parse_pid(text: &str) -> Option<u16> {
    (text.len() == 4 && text.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| u16::from_str_radix(text, 16).ok())
        .flatten()
}

fn hex4(bytes: &[u8]) -> Option<u16> {
    if bytes.len() != 4 || !bytes.iter().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut value = 0u16;
    for byte in bytes {
        let digit = (*byte as char).to_digit(16)? as u16;
        value = (value << 4) | digit;
    }
    Some(value)
}

/// Parse a HID interface path of the form
/// `\\?\hid#vid_XXXX&pid_YYYY[&|#]...`, ignoring ASCII case.
pub fn path_identity(path: &str) -> Option<(u16, u16)> {
    const PREFIX: &[u8] = br"\\?\hid#vid_";
    const MIDDLE: &[u8] = b"&pid_";
    let bytes = path.as_bytes();
    if bytes.len() < PREFIX.len() + 4 + MIDDLE.len() + 5
        || !bytes[..PREFIX.len()].eq_ignore_ascii_case(PREFIX)
    {
        return None;
    }
    let vid = hex4(&bytes[PREFIX.len()..PREFIX.len() + 4])?;
    let middle = PREFIX.len() + 4;
    if !bytes[middle..middle + MIDDLE.len()].eq_ignore_ascii_case(MIDDLE) {
        return None;
    }
    let start = middle + MIDDLE.len();
    let pid = hex4(&bytes[start..start + 4])?;
    matches!(bytes[start + 4], b'&' | b'#').then_some((vid, pid))
}

/// Return the PID only for a HID path that belongs to the BeiTong vendor ID.
pub fn path_pid(path: &str) -> Option<u16> {
    path_identity(path).and_then(|(vid, pid)| (vid == VID).then_some(pid))
}

pub fn valid_target_path(path: &str, pid: u16) -> bool {
    path_pid(path) == Some(pid)
}

/// Resolve a model capability only from the exact internal HID path
/// (`20BC:<PID>`) and the matching PID argument. Cross-vendor paths, missing
/// paths and table misses all fail closed.
pub fn lookup_identity(pid: u16, path: &str) -> Option<Capability> {
    if !valid_target_path(path, pid) {
        return None;
    }
    lookup(pid)
}

pub fn lookup_path(path: &str) -> Option<Capability> {
    lookup(path_pid(path)?)
}

pub fn lookup_text(pid: &str, path: &str) -> Option<Capability> {
    lookup_identity(parse_pid(pid)?, path)
}

pub fn valid_bridge_target(path: &str, pid: u16) -> bool {
    lookup(pid).is_some() && valid_target_path(path, pid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn oracle() -> Value {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tests/fixtures/dualsense-auto-routing.matrix.json"
        )))
        .unwrap()
    }

    #[test]
    fn cap_01_pid_space_matches_the_matrix_oracle() {
        let oracle = oracle();
        assert_eq!(oracle["vid"], "20BC");
        let mut expected = std::collections::BTreeMap::new();
        for model in oracle["models"].as_array().unwrap() {
            let policy = model["policy"].as_str().unwrap();
            for pid in model["pids"].as_array().unwrap() {
                let pid = u16::from_str_radix(pid.as_str().unwrap(), 16).unwrap();
                assert!(
                    expected.insert(pid, policy.to_owned()).is_none(),
                    "duplicate oracle PID {pid:04X}"
                );
            }
        }
        assert_eq!(
            expected.len(),
            oracle["expectedPidCount"].as_u64().unwrap() as usize
        );
        assert_eq!(TABLE.len(), 50);

        let mut counts = std::collections::BTreeMap::new();
        for pid in 0..=u16::MAX {
            match lookup(pid) {
                Some(entry) => {
                    assert_eq!(
                        Some(entry.policy.as_str()),
                        expected.get(&pid).map(String::as_str),
                        "policy mismatch for {pid:04X}"
                    );
                    *counts.entry(entry.policy).or_insert(0usize) += 1;
                }
                None => assert!(!expected.contains_key(&pid), "missing {pid:04X}"),
            }
        }
        for (name, policy) in [
            ("S6", Policy::S6),
            ("F4", Policy::F4),
            ("R4", Policy::R4),
            ("G4", Policy::G4),
        ] {
            let count = oracle["policies"][name]["expectedPidCount"]
                .as_u64()
                .unwrap() as usize;
            assert_eq!(counts.get(&policy).copied(), Some(count), "{name}");
        }
        for reject in oracle["reject"].as_array().unwrap() {
            let vid = reject["vid"].as_str().unwrap();
            let pid = u16::from_str_radix(reject["pid"].as_str().unwrap(), 16).unwrap();
            if vid.eq_ignore_ascii_case("20BC") {
                assert!(lookup(pid).is_none(), "rejected PID {pid:04X}");
            }
            assert!(!valid_bridge_target(
                &format!(r"\\?\hid#vid_{vid}&pid_{pid:04x}&mi_02#x"),
                pid
            ));
        }
        assert_eq!(
            TABLE
                .iter()
                .filter(|entry| entry.policy == Policy::S6)
                .count(),
            10
        );
        assert_eq!(
            TABLE
                .iter()
                .filter(|entry| entry.policy == Policy::F4)
                .count(),
            6
        );
        assert_eq!(
            TABLE
                .iter()
                .filter(|entry| entry.policy == Policy::R4)
                .count(),
            28
        );
        assert_eq!(
            TABLE
                .iter()
                .filter(|entry| entry.policy == Policy::G4)
                .count(),
            6
        );
        for entry in TABLE {
            let expected = &oracle["policies"][entry.policy.as_str()];
            assert_eq!(
                entry.nominal_channels(),
                expected["nominalChannels"].as_u64().unwrap() as u8
            );
            assert_eq!(entry.shoulders(), expected["shoulders"].as_bool().unwrap());
            assert_eq!(
                entry.motion_capable(),
                expected["motionCapable"].as_bool().unwrap()
            );
            assert_eq!(
                entry.isolation_capable(),
                expected["isolationCapable"].as_bool().unwrap()
            );
            assert_eq!(entry.game_force(), expected["gameForce"].as_bool().unwrap());
            assert_eq!(
                entry.game_pulse_candidate(),
                expected["gamePulseCandidate"].as_bool().unwrap()
            );
            assert_eq!(
                entry.game_pulse_enabled_by_default(),
                expected["gamePulseEnabledByDefault"].as_bool().unwrap()
            );
            assert_eq!(
                entry.audio_triggers(),
                expected["audioTriggers"].as_bool().unwrap()
            );
            assert_eq!(
                entry.trigger_kind().as_str(),
                expected["triggerKind"].as_str().unwrap()
            );
            assert_eq!(
                entry.layout,
                match expected["layout"].as_str().unwrap() {
                    "Six" => Layout::Six,
                    "Force" => Layout::Force,
                    "Rumble" => Layout::Rumble,
                    other => panic!("unknown layout {other}"),
                }
            );
            let slots: Vec<usize> = entry.report_slots().to_vec();
            let expected_slots: Vec<usize> = expected["reportSlots"]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value.as_u64().unwrap() as usize)
                .collect();
            assert_eq!(slots, expected_slots);
            assert_eq!(entry.report_indices().collect::<Vec<_>>(), expected_slots);
            let mut mask = 0u8;
            for slot in entry.report_slots() {
                mask |= 1 << slot;
            }
            assert_eq!(entry.report_mask(), mask);
            let expected_opcodes: Vec<u8> = expected["allowedOpcodes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| u8::from_str_radix(value.as_str().unwrap(), 16).unwrap())
                .collect();
            assert_eq!(entry.allowed_opcodes(), expected_opcodes.as_slice());
        }
        assert_eq!(Policy::S6.allowed_opcodes(), &[0x76, 0x16, 0x56, 0x35]);
        assert_eq!(Policy::F4.allowed_opcodes(), &[0x16, 0x56]);
        assert_eq!(Policy::R4.allowed_opcodes(), &[0x16]);
        assert_eq!(Policy::G4.allowed_opcodes(), &[0x16]);
        assert!(Policy::S6.allows_opcode(0x35));
        assert!(!Policy::F4.allows_opcode(0x76));
        assert!(!Policy::R4.allows_opcode(0x56));
        assert!(!Policy::G4.allows_opcode(0x35));
    }

    #[test]
    fn path_and_pid_boundaries_reject_malformed_targets() {
        assert_eq!(parse_pid("5191"), Some(0x5191));
        assert_eq!(parse_pid("519a"), Some(0x519A));
        assert_eq!(parse_pid("519"), None);
        assert_eq!(parse_pid("51910"), None);
        assert_eq!(parse_pid("0x51"), None);
        assert_eq!(parse_pid("51 1"), None);
        assert_eq!(parse_pid("５１９１"), None);

        assert_eq!(
            path_pid(r"\\?\HID#VID_20bc&PID_518b&mi_02#foo"),
            Some(0x518B)
        );
        assert_eq!(path_pid(r"\\?\hid#vid_20bc&pid_5191#x"), Some(0x5191));
        for bad in [
            r"\\?\hid#vid_20bc&pid_51910#x",
            r"\\?\hid#vid_20dd&pid_5191#x",
            r"\\?\usb#vid_20bc&pid_5191#x",
            r"\\?\hid#vid_20bc&pid_5191",
            r"\\?\hid#vid_20bc&pid_519",
            r"\\?\hid#vid_20bc&pid_5191x#",
            r"\\?\hid#vid_20bc#pid_5191#",
            r"fixture",
            "",
        ] {
            assert_eq!(path_pid(bad), None, "{bad}");
            assert!(!valid_target_path(bad, 0x5191), "{bad}");
        }
        assert!(!valid_target_path(r"\\?\hid#vid_20bc&pid_5190#x", 0x5191));
        assert!(valid_bridge_target(
            r"\\?\hid#vid_20bc&pid_5191&mi_02#x",
            0x5191
        ));
        assert!(!valid_bridge_target(r"\\?\hid#vid_20bc&pid_5196#x", 0x5196));
        assert!(!valid_bridge_target(r"\\?\hid#vid_20bc&pid_0000#x", 0));
        assert_eq!(
            path_identity(r"\\?\hid#vid_20dd&pid_5191#x"),
            Some((0x20dd, 0x5191))
        );
        assert!(!pulse_emulation_enabled(0x5191));
    }

    #[test]
    fn supports_and_effective_route_are_policy_truth_not_legacy_flags() {
        for (policy, expected) in [
            (Policy::S6, [true, true, true, true, true, true]),
            (Policy::F4, [false, false, true, true, true, true]),
            (Policy::R4, [false, false, true, true, true, true]),
            (Policy::G4, [false, false, true, true, false, false]),
        ] {
            for (index, position) in Position::ALL.into_iter().enumerate() {
                assert_eq!(policy.supports(position), expected[index], "{policy:?}");
                assert_eq!(policy.supports_position(position), expected[index]);
                assert_eq!(policy.supports_channel(index), expected[index]);
            }
            assert!(!policy.supports_channel(6));
            assert!(!policy.supports_channel(usize::MAX));
        }

        let s6_split = Policy::S6.effective_route(true, false, true);
        assert_eq!(s6_split.channels, [true, true, false, false, true, true]);
        assert_eq!(s6_split.report_mask, 0b1_1011);
        assert!(s6_split.mechanical_resistance);
        assert!(!s6_split.trigger_vibration);

        let f4_split = Policy::F4.effective_route(true, false, true);
        assert_eq!(f4_split.channels, [false, false, false, false, true, true]);
        assert_eq!(f4_split.report_mask, 0b1_1000);
        assert!(f4_split.mechanical_resistance);

        let r4_audio = Policy::R4.effective_route(true, true, false);
        assert_eq!(r4_audio.channels, [false, false, true, true, true, true]);
        assert_eq!(r4_audio.report_mask, 0b0_0100);
        assert!(r4_audio.shared_grip_report);
        assert!(r4_audio.trigger_vibration);
        assert!(!r4_audio.mechanical_resistance);

        for route in [
            Policy::R4.effective_route(true, false, true),
            Policy::R4.effective_route(true, false, false),
            Policy::R4.effective_route(true, true, true),
        ] {
            assert_eq!(route.channels, [false, false, false, false, false, false]);
            assert_eq!(route.report_mask, 0);
            assert!(!route.trigger_vibration);
        }

        let g4 = Policy::G4.effective_route(true, true, false);
        assert_eq!(g4.channels, [false, false, true, true, false, false]);
        assert_eq!(g4.report_mask, 0b0_0100);
        assert_eq!(g4.trigger_kind, TriggerKind::None);
        assert!(!g4.mechanical_resistance);
        assert!(!g4.trigger_vibration);

        let fallback = Policy::S6.effective_route(false, true, false);
        assert_eq!(fallback.channels, [false, false, true, true, false, false]);
        assert_eq!(fallback.report_mask, 0);
        let unknown = grip_only_route(true, false);
        assert_eq!(unknown.channels, [false, false, true, true, false, false]);
        assert_eq!(unknown.report_mask, 0);
        assert_eq!(unknown.policy, None);
        assert_eq!(unknown.trigger_kind, TriggerKind::None);
    }

    #[test]
    fn typed_identity_rejects_cross_vendor_and_missing_paths() {
        assert_eq!(
            lookup_identity(0x5174, r"\\?\hid#vid_20bc&pid_5174&mi_02#x")
                .unwrap()
                .policy,
            Policy::S6
        );
        assert!(lookup_identity(0x5174, r"\\?\hid#vid_20dd&pid_5174&mi_02#x").is_none());
        assert!(lookup_identity(0x5191, r"\\?\hid#vid_20bc&pid_5174&mi_02#x").is_none());
        assert!(lookup_identity(0x5196, r"\\?\hid#vid_20bc&pid_5196&mi_02#x").is_none());
        assert!(lookup_identity(0x2501, r"\\?\hid#vid_37d7&pid_2501&mi_02#x").is_none());
        assert!(lookup_path(r"\\?\hid#vid_20dd&pid_5191#x").is_none());
        assert!(lookup_text("5174", r"\\?\hid#vid_37d7&pid_5174#x").is_none());
        assert_eq!(
            lookup_text("5191", r"\\?\hid#vid_20bc&pid_5191#x")
                .unwrap()
                .policy,
            Policy::R4
        );
    }
}
