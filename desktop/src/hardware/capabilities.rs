// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
//! Versioned, presentation-facing hardware capability DTO shared by the desktop
//! hardware API and WebUI. It describes documented model capabilities and
//! observed evidence separately from the legacy top-level device fields and
//! never authorizes hardware writes on its own.

use super::mapped_input::Descriptor;
use crate::capability::{self, Capability, Policy, TriggerKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(super) const VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Brand {
    Beitong,
    Flydigi,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum ModelPolicy {
    S6,
    F4,
    R4,
    G4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum IdentitySource {
    CatalogPid,
    CatalogPidProductString,
    FlydigiVendorPid,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Presence {
    Present,
    Absent,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Connection {
    Confirmed,
    Standby,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Transport {
    Usb,
    Receiver,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Binding {
    Unverified,
    Ambiguous,
    Verified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum PositionId {
    LeftShoulder,
    RightShoulder,
    LeftGrip,
    RightGrip,
    LeftTrigger,
    RightTrigger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum PositionKind {
    Shoulder,
    Grip,
    Trigger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Availability {
    Available,
    Unavailable,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum HapticEffect {
    Vibration,
    Force,
    None,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum AudioRelation {
    Independent,
    Shared,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum TriggerVibration {
    None,
    Shared,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum TriggerResistance {
    Supported,
    DocumentedIntent,
    None,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum DspShape {
    Six,
    Four,
    DualGripContinuous,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum DspOutput {
    None,
    Six,
    Four,
    GripOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum OutputReason {
    #[serde(rename = "unsupported_product")]
    UnsupportedProduct,
    #[serde(rename = "session_attached")]
    SessionAttached,
    #[serde(rename = "ambiguous_device")]
    AmbiguousDevice,
    #[serde(rename = "control_unavailable")]
    ControlUnavailable,
    #[serde(rename = "input_unavailable")]
    InputUnavailable,
    #[serde(rename = "standby")]
    Standby,
    #[serde(rename = "readonly_candidate")]
    ReadonlyCandidate,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ModelIdentity {
    pub brand: Brand,
    pub code: Option<String>,
    pub name: Option<String>,
    pub vendor_id: Option<String>,
    pub product_id: Option<String>,
    pub identity: IdentitySource,
    /// Engine policy used for this model; null when no capability table entry
    /// applies (unknown, unsupported, or Flydigi's read-only candidate).
    pub policy: Option<ModelPolicy>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Evidence {
    pub physical_device: Presence,
    pub receiver: Presence,
    pub controller_connection: Connection,
    pub transport: Transport,
    pub input_observed: bool,
    pub physical_binding: Binding,
    pub direct_control: bool,
    pub session_attached: bool,
    pub hardware_verified: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PhysicalCapabilities {
    pub positions: Vec<PhysicalPosition>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PhysicalPosition {
    pub id: PositionId,
    pub kind: PositionKind,
    pub presence: Presence,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AudioCapabilities {
    pub max_channels: u8,
    pub positions: Vec<AudioPosition>,
    pub relation: AudioRelation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AudioPosition {
    pub id: PositionId,
    pub kind: PositionKind,
    pub availability: Availability,
    pub independent: bool,
    pub effect: HapticEffect,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TriggerCapabilities {
    pub vibration: TriggerVibration,
    pub mechanical_resistance: TriggerResistance,
    /// Legacy per-PID shared linear/trigger mapping flag. R4's shared/impulse
    /// behavior is described by `audio.relation` and `triggers.vibration`.
    pub shared_triggers: bool,
    pub game_pulse_candidate: bool,
    pub game_pulse_enabled: bool,
    pub game_pulse_default_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DspCapabilities {
    pub nominal_shape: DspShape,
    pub enabled_output: DspOutput,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OutputCapabilities {
    pub application_eligible: bool,
    pub hardware_verified: bool,
    pub reason: Option<OutputReason>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NativeCapabilities {
    /// Independent native button input (legacy `nativeButtons`).
    pub input: bool,
    /// Raw M-only combo observation mode; only meaningful with `input`.
    pub raw_m: bool,
    /// Motion / gyro capability (legacy `motion`, S6 only).
    pub gyro: bool,
    /// A known DualSense bridge policy exists for this model.
    pub dual_sense: bool,
    /// HidHide/isolation capability, not proof that a driver is installed.
    pub driver: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct HardwareCapabilities {
    pub version: u8,
    pub model: ModelIdentity,
    pub evidence: Evidence,
    pub physical: PhysicalCapabilities,
    pub audio: AudioCapabilities,
    pub triggers: TriggerCapabilities,
    pub dsp: DspCapabilities,
    pub output: OutputCapabilities,
    pub native: NativeCapabilities,
    /// Independent read-only evidence for an exact typed IG_0x mapped input path.
    /// It never changes `physicalBinding`, which remains reserved for the
    /// unverified XInput slot mapping.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mapped_input: Option<MappedInputEvidence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MappedInputEvidence {
    pub source: String,
    pub mapped_physical_binding_verified: bool,
    pub descriptor: Option<Descriptor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface_group: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FlydigiBus {
    Wireless,
    Wired,
    Unknown,
}

/// Facts gathered by discovery. `unique_physical` defaults to true so unit
/// fixtures that do not model duplicate PIDs still exercise the normal path.
#[derive(Clone, Copy, Debug)]
pub(super) struct Facts {
    pub unique_physical: bool,
    pub association_conflict: bool,
    pub session_attached: bool,
    pub standby: bool,
}

impl Default for Facts {
    fn default() -> Self {
        Self {
            unique_physical: true,
            association_conflict: false,
            session_attached: false,
            standby: false,
        }
    }
}

pub(super) struct BeitongInput<'a> {
    pub pid: &'a str,
    pub path: &'a str,
    pub code: &'a str,
    pub name: &'a str,
    pub identity: IdentitySource,
    pub receiver: bool,
    pub transport: Transport,
    pub direct: bool,
    pub input: bool,
    pub shared_triggers: bool,
    pub native_buttons: bool,
    pub facts: Facts,
}

const POSITIONS: [(PositionId, PositionKind); 6] = [
    (PositionId::LeftShoulder, PositionKind::Shoulder),
    (PositionId::RightShoulder, PositionKind::Shoulder),
    (PositionId::LeftGrip, PositionKind::Grip),
    (PositionId::RightGrip, PositionKind::Grip),
    (PositionId::LeftTrigger, PositionKind::Trigger),
    (PositionId::RightTrigger, PositionKind::Trigger),
];

fn unknown_model(vendor_id: Option<&str>, product_id: Option<&str>) -> ModelIdentity {
    ModelIdentity {
        brand: Brand::Unknown,
        code: None,
        name: None,
        vendor_id: vendor_id.map(str::to_owned),
        product_id: product_id.map(str::to_owned),
        identity: IdentitySource::Unknown,
        policy: None,
    }
}

fn unknown_capabilities(model: ModelIdentity) -> HardwareCapabilities {
    let positions = POSITIONS
        .iter()
        .map(|&(id, kind)| PhysicalPosition {
            id,
            kind,
            presence: Presence::Unknown,
        })
        .collect();
    let audio = POSITIONS
        .iter()
        .map(|&(id, kind)| AudioPosition {
            id,
            kind,
            availability: Availability::Unavailable,
            independent: false,
            effect: HapticEffect::Unknown,
        })
        .collect();
    HardwareCapabilities {
        version: VERSION,
        model,
        evidence: Evidence {
            physical_device: Presence::Unknown,
            receiver: Presence::Unknown,
            controller_connection: Connection::Unknown,
            transport: Transport::Unknown,
            input_observed: false,
            physical_binding: Binding::Unverified,
            direct_control: false,
            session_attached: false,
            hardware_verified: false,
        },
        physical: PhysicalCapabilities { positions },
        audio: AudioCapabilities {
            max_channels: 0,
            positions: audio,
            relation: AudioRelation::Unknown,
        },
        triggers: TriggerCapabilities {
            vibration: TriggerVibration::Unknown,
            mechanical_resistance: TriggerResistance::Unknown,
            shared_triggers: false,
            game_pulse_candidate: false,
            game_pulse_enabled: false,
            game_pulse_default_enabled: false,
        },
        dsp: DspCapabilities {
            nominal_shape: DspShape::Unknown,
            enabled_output: DspOutput::None,
        },
        output: OutputCapabilities {
            application_eligible: false,
            hardware_verified: false,
            reason: Some(OutputReason::UnsupportedProduct),
        },
        native: NativeCapabilities {
            input: false,
            raw_m: false,
            gyro: false,
            dual_sense: false,
            driver: false,
        },
        mapped_input: None,
    }
}

pub(super) fn beitong(input: BeitongInput<'_>) -> HardwareCapabilities {
    let pid_num = capability::parse_pid(input.pid);
    let observed = capability::path_identity(input.path);
    let path_ok = pid_num.is_some() && observed == pid_num.map(|pid| (capability::VID, pid));
    if !path_ok || input.code.is_empty() {
        let vendor = observed.map(|(vid, _)| format!("{vid:04X}"));
        let product = observed
            .map(|(_, pid)| format!("{pid:04X}"))
            .or_else(|| pid_num.map(|pid| format!("{pid:04X}")));
        return unknown_capabilities(unknown_model(vendor.as_deref(), product.as_deref()));
    }
    let pid = pid_num.expect("checked above");
    let entry: Option<Capability> = capability::lookup(pid);
    let policy = entry.map(|entry| entry.policy);
    let identity = match input.identity {
        IdentitySource::CatalogPidProductString => IdentitySource::CatalogPidProductString,
        _ => IdentitySource::CatalogPid,
    };
    let model = ModelIdentity {
        brand: Brand::Beitong,
        code: Some(input.code.to_owned()),
        name: Some(input.name.to_owned()),
        vendor_id: Some(format!("{:04X}", capability::VID)),
        product_id: Some(format!("{pid:04X}")),
        identity,
        policy: policy.map(|policy| match policy {
            Policy::S6 => ModelPolicy::S6,
            Policy::F4 => ModelPolicy::F4,
            Policy::R4 => ModelPolicy::R4,
            Policy::G4 => ModelPolicy::G4,
        }),
    };
    let ambiguous = !input.facts.unique_physical || input.facts.association_conflict;
    let ready = entry.is_some()
        && input.input
        && !ambiguous
        && !input.facts.session_attached
        && !input.facts.standby;
    let reason = if entry.is_none() {
        Some(OutputReason::UnsupportedProduct)
    } else if input.facts.session_attached {
        Some(OutputReason::SessionAttached)
    } else if ambiguous {
        Some(OutputReason::AmbiguousDevice)
    } else if input.facts.standby {
        Some(OutputReason::Standby)
    } else if !input.input {
        Some(if input.direct {
            OutputReason::InputUnavailable
        } else {
            OutputReason::ControlUnavailable
        })
    } else {
        None
    };
    let eligible = reason.is_none();
    let connection = if ambiguous || input.facts.session_attached {
        Connection::Unknown
    } else if input.facts.standby {
        Connection::Standby
    } else if input.input {
        Connection::Confirmed
    } else {
        Connection::Unknown
    };

    let mut physical = Vec::with_capacity(POSITIONS.len());
    let mut audio = Vec::with_capacity(POSITIONS.len());
    for (id, kind) in POSITIONS {
        let presence = match (entry, policy, kind) {
            (None, _, _) | (_, None, _) => Presence::Unknown,
            (Some(_), Some(policy), PositionKind::Shoulder) => {
                if policy.shoulders() {
                    Presence::Present
                } else {
                    Presence::Absent
                }
            }
            (Some(_), Some(_), PositionKind::Grip) => Presence::Present,
            (Some(_), Some(policy), PositionKind::Trigger) => {
                if policy.audio_triggers() {
                    Presence::Present
                } else {
                    Presence::Absent
                }
            }
        };
        physical.push(PhysicalPosition { id, kind, presence });
        let available = ready
            && match kind {
                PositionKind::Shoulder => input.direct && policy.is_some_and(Policy::shoulders),
                PositionKind::Grip => true,
                PositionKind::Trigger => input.direct && policy.is_some_and(Policy::audio_triggers),
            };
        let independent = available
            && match kind {
                PositionKind::Shoulder => policy.is_some_and(Policy::shoulders),
                PositionKind::Grip => true,
                PositionKind::Trigger => {
                    policy.is_some_and(|policy| matches!(policy, Policy::S6 | Policy::F4))
                        && !input.shared_triggers
                }
            };
        let effect = match (entry, kind) {
            (None, _) => HapticEffect::Unknown,
            (Some(_), PositionKind::Shoulder | PositionKind::Grip) => HapticEffect::Vibration,
            (Some(entry), PositionKind::Trigger) => match entry.trigger_kind() {
                TriggerKind::Force => HapticEffect::Force,
                TriggerKind::Rumble => HapticEffect::Vibration,
                TriggerKind::None => HapticEffect::None,
            },
        };
        audio.push(AudioPosition {
            id,
            kind,
            availability: if entry.is_none() || !available {
                Availability::Unavailable
            } else {
                Availability::Available
            },
            independent,
            effect,
        });
    }
    let max_channels = audio
        .iter()
        .filter(|position| position.availability == Availability::Available)
        .count() as u8;
    let relation = match policy {
        None => AudioRelation::Unknown,
        Some(Policy::R4) => AudioRelation::Shared,
        Some(Policy::S6 | Policy::F4 | Policy::G4) => AudioRelation::Independent,
    };
    let (vibration, mechanical_resistance) = match policy {
        Some(Policy::S6 | Policy::F4) => (TriggerVibration::None, TriggerResistance::Supported),
        Some(Policy::R4) => (TriggerVibration::Shared, TriggerResistance::None),
        Some(Policy::G4) => (TriggerVibration::None, TriggerResistance::None),
        None => (TriggerVibration::Unknown, TriggerResistance::Unknown),
    };
    let (nominal_shape, enabled_output) = match (entry, policy) {
        (None, _) | (_, None) => (DspShape::Unknown, DspOutput::None),
        (Some(_), Some(policy)) => {
            let nominal = if policy == Policy::S6 {
                DspShape::Six
            } else {
                DspShape::Four
            };
            let enabled = if !eligible {
                DspOutput::None
            } else if !input.direct || policy == Policy::G4 {
                DspOutput::GripOnly
            } else if policy == Policy::S6 {
                DspOutput::Six
            } else {
                DspOutput::Four
            };
            (nominal, enabled)
        }
    };
    let native = NativeCapabilities {
        input: entry.is_some() && input.native_buttons,
        raw_m: entry.is_some() && input.native_buttons,
        gyro: entry.is_some_and(|entry| entry.motion_capable()),
        dual_sense: entry.is_some(),
        driver: entry.is_some_and(|entry| entry.isolation_capable()),
    };
    HardwareCapabilities {
        version: VERSION,
        model,
        evidence: Evidence {
            physical_device: Presence::Present,
            receiver: if input.receiver {
                Presence::Present
            } else if input.transport == Transport::Usb {
                Presence::Absent
            } else {
                Presence::Unknown
            },
            controller_connection: connection,
            transport: input.transport,
            input_observed: input.input,
            physical_binding: if ambiguous {
                Binding::Ambiguous
            } else {
                Binding::Unverified
            },
            direct_control: input.direct,
            session_attached: input.facts.session_attached,
            hardware_verified: false,
        },
        physical: PhysicalCapabilities {
            positions: physical,
        },
        audio: AudioCapabilities {
            max_channels,
            positions: audio,
            relation,
        },
        triggers: TriggerCapabilities {
            vibration,
            mechanical_resistance,
            shared_triggers: entry.is_some() && input.shared_triggers,
            game_pulse_candidate: entry.is_some_and(|entry| entry.game_pulse_candidate()),
            game_pulse_enabled: entry.is_some_and(|entry| {
                entry.game_pulse_candidate() && capability::pulse_emulation_enabled(entry.pid)
            }),
            game_pulse_default_enabled: false,
        },
        dsp: DspCapabilities {
            nominal_shape,
            enabled_output,
        },
        output: OutputCapabilities {
            application_eligible: eligible,
            hardware_verified: false,
            reason,
        },
        native,
        mapped_input: None,
    }
}

/// Read-only APEX 5 candidate. Only exact 37D7:2501 identity with observed
/// container evidence is recognized; physical binding and output remain
/// unverified even when an XInput slot was observed.
#[cfg(test)]
pub(super) fn flydigi(
    identity_ok: bool,
    input: bool,
    observed_vendor: Option<&str>,
    observed_product: Option<&str>,
) -> HardwareCapabilities {
    flydigi_with_mapped(
        identity_ok,
        input,
        observed_vendor,
        observed_product,
        None,
        FlydigiBus::Unknown,
    )
}

pub(super) fn flydigi_with_mapped(
    identity_ok: bool,
    input: bool,
    observed_vendor: Option<&str>,
    observed_product: Option<&str>,
    mapped_input: Option<MappedInputEvidence>,
    bus: FlydigiBus,
) -> HardwareCapabilities {
    if !identity_ok {
        return unknown_capabilities(unknown_model(observed_vendor, observed_product));
    }
    let model = ModelIdentity {
        brand: Brand::Flydigi,
        code: Some("APEX5".into()),
        name: Some("飞智八爪鱼5（APEX 5）".into()),
        vendor_id: Some("37D7".into()),
        product_id: Some("2501".into()),
        identity: IdentitySource::FlydigiVendorPid,
        policy: None,
    };
    let physical = POSITIONS
        .iter()
        .map(|&(id, kind)| PhysicalPosition {
            id,
            kind,
            presence: match kind {
                PositionKind::Shoulder => Presence::Absent,
                PositionKind::Grip => Presence::Present,
                PositionKind::Trigger => Presence::Present,
            },
        })
        .collect();
    let audio = POSITIONS
        .iter()
        .map(|&(id, kind)| AudioPosition {
            id,
            kind,
            availability: Availability::Unavailable,
            independent: false,
            effect: HapticEffect::None,
        })
        .collect();
    HardwareCapabilities {
        version: VERSION,
        model,
        evidence: Evidence {
            physical_device: Presence::Present,
            receiver: match bus {
                FlydigiBus::Wireless => Presence::Present,
                FlydigiBus::Wired => Presence::Absent,
                FlydigiBus::Unknown => Presence::Unknown,
            },
            controller_connection: Connection::Unknown,
            transport: match bus {
                FlydigiBus::Wireless => Transport::Receiver,
                FlydigiBus::Wired => Transport::Usb,
                FlydigiBus::Unknown => Transport::Unknown,
            },
            input_observed: input,
            physical_binding: Binding::Unverified,
            direct_control: false,
            session_attached: false,
            hardware_verified: false,
        },
        physical: PhysicalCapabilities {
            positions: physical,
        },
        audio: AudioCapabilities {
            max_channels: 0,
            positions: audio,
            relation: AudioRelation::Unknown,
        },
        triggers: TriggerCapabilities {
            vibration: TriggerVibration::Unknown,
            mechanical_resistance: TriggerResistance::DocumentedIntent,
            shared_triggers: false,
            game_pulse_candidate: false,
            game_pulse_enabled: false,
            game_pulse_default_enabled: false,
        },
        dsp: DspCapabilities {
            nominal_shape: DspShape::DualGripContinuous,
            enabled_output: DspOutput::None,
        },
        output: OutputCapabilities {
            application_eligible: false,
            hardware_verified: false,
            reason: Some(OutputReason::ReadonlyCandidate),
        },
        native: NativeCapabilities {
            input: false,
            raw_m: false,
            gyro: false,
            dual_sense: false,
            driver: false,
        },
        mapped_input,
    }
}

/// A device merged back from an active session keeps its documented model
/// capabilities but must no longer claim application output eligibility.
pub(super) fn mark_session_attached(device: &mut Value) {
    let Some(raw) = device.get("hardwareCapabilities").cloned() else {
        return;
    };
    let Ok(mut capabilities) = serde_json::from_value::<HardwareCapabilities>(raw) else {
        return;
    };
    capabilities.evidence.session_attached = true;
    capabilities.evidence.controller_connection = Connection::Unknown;
    capabilities.output.application_eligible = false;
    if !matches!(
        capabilities.output.reason,
        Some(OutputReason::UnsupportedProduct | OutputReason::ReadonlyCandidate)
    ) {
        capabilities.output.reason = Some(OutputReason::SessionAttached);
    }
    capabilities.audio.max_channels = 0;
    for position in &mut capabilities.audio.positions {
        position.availability = Availability::Unavailable;
        position.independent = false;
    }
    capabilities.dsp.enabled_output = DspOutput::None;
    if let Ok(value) = serde_json::to_value(capabilities) {
        device["hardwareCapabilities"] = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_path(pid: &str) -> String {
        format!(
            r"\\?\hid#vid_20bc&pid_{}&mi_02#fixture",
            pid.to_ascii_lowercase()
        )
    }

    fn build(
        pid: &str,
        code: &str,
        direct: bool,
        input: bool,
        shared_triggers: bool,
        native_buttons: bool,
        facts: Facts,
    ) -> HardwareCapabilities {
        let path = valid_path(pid);
        beitong(BeitongInput {
            pid,
            path: &path,
            code,
            name: code,
            identity: IdentitySource::CatalogPid,
            receiver: pid == "5174",
            transport: if pid == "5174" {
                Transport::Receiver
            } else if pid == "5173" {
                Transport::Usb
            } else {
                Transport::Unknown
            },
            direct,
            input,
            shared_triggers,
            native_buttons,
            facts,
        })
    }

    fn physical(dto: &HardwareCapabilities, id: PositionId) -> Presence {
        dto.physical
            .positions
            .iter()
            .find(|position| position.id == id)
            .expect("six named physical positions")
            .presence
    }

    fn audio(dto: &HardwareCapabilities, id: PositionId) -> &AudioPosition {
        dto.audio
            .positions
            .iter()
            .find(|position| position.id == id)
            .expect("six named audio positions")
    }

    fn present_count(dto: &HardwareCapabilities) -> usize {
        dto.physical
            .positions
            .iter()
            .filter(|position| position.presence == Presence::Present)
            .count()
    }

    fn available_count(dto: &HardwareCapabilities) -> usize {
        dto.audio
            .positions
            .iter()
            .filter(|position| position.availability == Availability::Available)
            .count()
    }

    #[test]
    fn schema_is_versioned_camel_case_and_round_trips() {
        let dto = build("5174", "KP70C", true, true, false, true, Facts::default());
        let value = serde_json::to_value(&dto).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["model"]["brand"], "beitong");
        assert_eq!(value["model"]["code"], "KP70C");
        assert_eq!(value["model"]["vendorId"], "20BC");
        assert_eq!(value["model"]["productId"], "5174");
        assert_eq!(value["model"]["identity"], "catalogPid");
        assert_eq!(value["model"]["policy"], "S6");
        assert_eq!(value["evidence"]["physicalDevice"], "present");
        assert_eq!(value["evidence"]["receiver"], "present");
        assert_eq!(value["evidence"]["controllerConnection"], "confirmed");
        assert_eq!(value["evidence"]["transport"], "receiver");
        assert_eq!(value["evidence"]["inputObserved"], true);
        assert_eq!(value["evidence"]["physicalBinding"], "unverified");
        assert_eq!(value["evidence"]["directControl"], true);
        assert_eq!(value["evidence"]["sessionAttached"], false);
        assert_eq!(value["evidence"]["hardwareVerified"], false);
        assert_eq!(value["physical"]["positions"][0]["id"], "leftShoulder");
        assert_eq!(value["physical"]["positions"][0]["kind"], "shoulder");
        assert_eq!(value["physical"]["positions"][0]["presence"], "present");
        assert_eq!(value["audio"]["maxChannels"], 6);
        assert_eq!(value["audio"]["relation"], "independent");
        assert_eq!(value["audio"]["positions"][0]["availability"], "available");
        assert_eq!(value["audio"]["positions"][0]["independent"], true);
        assert_eq!(value["audio"]["positions"][0]["effect"], "vibration");
        assert_eq!(value["triggers"]["vibration"], "none");
        assert_eq!(value["triggers"]["mechanicalResistance"], "supported");
        assert_eq!(value["triggers"]["sharedTriggers"], false);
        assert_eq!(value["triggers"]["gamePulseCandidate"], false);
        assert_eq!(value["triggers"]["gamePulseEnabled"], false);
        assert_eq!(value["triggers"]["gamePulseDefaultEnabled"], false);
        assert_eq!(value["dsp"]["nominalShape"], "six");
        assert_eq!(value["dsp"]["enabledOutput"], "six");
        assert_eq!(value["output"]["applicationEligible"], true);
        assert_eq!(value["output"]["hardwareVerified"], false);
        assert!(value["output"]["reason"].is_null());
        assert_eq!(value["native"]["input"], true);
        assert_eq!(value["native"]["rawM"], true);
        assert_eq!(value["native"]["gyro"], true);
        assert_eq!(value["native"]["dualSense"], true);
        assert_eq!(value["native"]["driver"], true);
        let serialized = value.to_string();
        assert!(!serialized.contains("reportPath"));
        assert!(!serialized.contains("\"path\""));
        let decoded: HardwareCapabilities = serde_json::from_value(value).unwrap();
        assert_eq!(decoded, dto);
    }

    #[test]
    fn explicit_policy_table_distinguishes_physical_and_audio_positions() {
        let s6_receiver = build("5174", "KP70C", true, true, false, true, Facts::default());
        assert_eq!(s6_receiver.model.policy, Some(ModelPolicy::S6));
        assert_eq!(s6_receiver.audio.max_channels, 6);
        assert_eq!(present_count(&s6_receiver), 6);
        assert_eq!(available_count(&s6_receiver), 6);
        assert_eq!(s6_receiver.audio.relation, AudioRelation::Independent);
        assert_eq!(s6_receiver.triggers.vibration, TriggerVibration::None);
        assert_eq!(
            s6_receiver.triggers.mechanical_resistance,
            TriggerResistance::Supported
        );
        assert_eq!(s6_receiver.dsp.nominal_shape, DspShape::Six);
        assert_eq!(s6_receiver.dsp.enabled_output, DspOutput::Six);
        assert!(s6_receiver.output.application_eligible);
        assert_eq!(s6_receiver.evidence.transport, Transport::Receiver);
        assert!(s6_receiver.native.input);
        assert!(s6_receiver.native.raw_m);
        assert!(s6_receiver.native.gyro);
        assert!(s6_receiver.native.dual_sense);
        assert!(s6_receiver.native.driver);

        let s6_usb = build("5173", "KP70C", true, true, false, true, Facts::default());
        assert_eq!(s6_usb.audio.max_channels, 6);
        assert_eq!(s6_usb.dsp.enabled_output, DspOutput::Six);
        assert_eq!(s6_usb.evidence.transport, Transport::Usb);
        assert_eq!(s6_usb.evidence.receiver, Presence::Absent);

        let f4 = build("512F", "KP70A", true, true, false, false, Facts::default());
        assert_eq!(f4.model.policy, Some(ModelPolicy::F4));
        assert_eq!(f4.audio.max_channels, 4);
        assert_eq!(present_count(&f4), 4);
        assert_eq!(available_count(&f4), 4);
        assert_eq!(f4.evidence.receiver, Presence::Unknown);
        assert_eq!(physical(&f4, PositionId::LeftShoulder), Presence::Absent);
        assert_eq!(physical(&f4, PositionId::LeftGrip), Presence::Present);
        assert_eq!(physical(&f4, PositionId::LeftTrigger), Presence::Present);
        assert_eq!(
            audio(&f4, PositionId::LeftTrigger).effect,
            HapticEffect::Force
        );
        assert_eq!(f4.triggers.vibration, TriggerVibration::None);
        assert_eq!(
            f4.triggers.mechanical_resistance,
            TriggerResistance::Supported
        );
        assert_eq!(f4.dsp.nominal_shape, DspShape::Four);
        assert_eq!(f4.dsp.enabled_output, DspOutput::Four);
        assert!(!f4.native.input);
        assert!(!f4.native.raw_m);
        assert!(!f4.native.gyro);
        assert!(f4.native.dual_sense);
        assert!(!f4.native.driver);

        let r4 = build("5133", "KP50B", true, true, false, false, Facts::default());
        assert_eq!(r4.model.policy, Some(ModelPolicy::R4));
        assert_eq!(r4.audio.max_channels, 4);
        assert_eq!(present_count(&r4), 4);
        assert_eq!(available_count(&r4), 4);
        assert_eq!(r4.evidence.receiver, Presence::Unknown);
        assert_eq!(r4.audio.relation, AudioRelation::Shared);
        assert_eq!(
            audio(&r4, PositionId::LeftTrigger).effect,
            HapticEffect::Vibration
        );
        assert!(!audio(&r4, PositionId::LeftTrigger).independent);
        assert!(audio(&r4, PositionId::LeftGrip).independent);
        assert_eq!(r4.triggers.vibration, TriggerVibration::Shared);
        assert_eq!(r4.triggers.mechanical_resistance, TriggerResistance::None);
        assert!(!r4.triggers.shared_triggers);
        assert!(r4.triggers.game_pulse_candidate);
        assert!(!r4.triggers.game_pulse_enabled);
        assert!(!r4.triggers.game_pulse_default_enabled);
        assert_eq!(r4.dsp.nominal_shape, DspShape::Four);
        assert_eq!(r4.dsp.enabled_output, DspOutput::Four);

        let shared_r4 = build("5158", "KP20D", true, true, true, false, Facts::default());
        assert_eq!(shared_r4.audio.max_channels, 4);
        assert_eq!(shared_r4.audio.relation, AudioRelation::Shared);
        assert!(shared_r4.triggers.shared_triggers);
        assert!(!audio(&shared_r4, PositionId::LeftTrigger).independent);
        assert_eq!(shared_r4.triggers.vibration, TriggerVibration::Shared);
        assert_eq!(
            shared_r4.triggers.mechanical_resistance,
            TriggerResistance::None
        );
        assert!(!shared_r4.triggers.game_pulse_enabled);

        let g4 = build("5126", "KP20A", true, true, false, false, Facts::default());
        assert_eq!(g4.model.policy, Some(ModelPolicy::G4));
        assert_eq!(g4.audio.max_channels, 2);
        assert_eq!(present_count(&g4), 2);
        assert_eq!(available_count(&g4), 2);
        assert_eq!(g4.evidence.receiver, Presence::Unknown);
        assert_eq!(physical(&g4, PositionId::LeftShoulder), Presence::Absent);
        assert_eq!(physical(&g4, PositionId::LeftTrigger), Presence::Absent);
        assert_eq!(physical(&g4, PositionId::LeftGrip), Presence::Present);
        assert_eq!(
            audio(&g4, PositionId::LeftGrip).availability,
            Availability::Available
        );
        assert_eq!(
            audio(&g4, PositionId::LeftTrigger).availability,
            Availability::Unavailable
        );
        assert_eq!(
            audio(&g4, PositionId::LeftTrigger).effect,
            HapticEffect::None
        );
        assert_eq!(g4.audio.relation, AudioRelation::Independent);
        assert_eq!(g4.triggers.vibration, TriggerVibration::None);
        assert_eq!(g4.triggers.mechanical_resistance, TriggerResistance::None);
        assert!(!g4.triggers.game_pulse_candidate);
        assert_eq!(g4.dsp.nominal_shape, DspShape::Four);
        assert_eq!(g4.dsp.enabled_output, DspOutput::GripOnly);
        assert!(g4.output.application_eligible);
    }

    #[test]
    fn unknown_invalid_vid_collision_and_absent_table_stay_conservative() {
        let unknown = build("9999", "", true, true, false, false, Facts::default());
        assert_eq!(unknown.model.brand, Brand::Unknown);
        assert_eq!(unknown.model.policy, None);
        assert!(unknown.model.code.is_none());
        assert!(
            unknown
                .physical
                .positions
                .iter()
                .all(|position| position.presence == Presence::Unknown)
        );
        assert_eq!(unknown.audio.max_channels, 0);
        assert!(
            unknown
                .audio
                .positions
                .iter()
                .all(|position| position.availability == Availability::Unavailable)
        );
        assert_eq!(
            unknown.output.reason,
            Some(OutputReason::UnsupportedProduct)
        );
        assert!(!unknown.output.application_eligible);
        assert!(!unknown.native.input && !unknown.native.gyro && !unknown.native.dual_sense);

        let collided = {
            let path = r"\\?\hid#vid_20dd&pid_5191&mi_02#fixture";
            beitong(BeitongInput {
                pid: "5191",
                path,
                code: "KP20EB",
                name: "KP20EB",
                identity: IdentitySource::CatalogPid,
                receiver: false,
                transport: Transport::Unknown,
                direct: true,
                input: true,
                shared_triggers: false,
                native_buttons: false,
                facts: Facts::default(),
            })
        };
        assert_eq!(collided.model.brand, Brand::Unknown);
        assert!(collided.model.code.is_none());
        assert_eq!(collided.model.vendor_id.as_deref(), Some("20DD"));
        assert_eq!(collided.model.product_id.as_deref(), Some("5191"));
        assert_eq!(collided.audio.max_channels, 0);
        assert_eq!(
            collided.output.reason,
            Some(OutputReason::UnsupportedProduct)
        );
        assert!(!collided.evidence.input_observed);
        assert!(!collided.evidence.direct_control);
        assert!(
            collided
                .physical
                .positions
                .iter()
                .all(|position| position.presence == Presence::Unknown)
        );

        let mismatched = {
            let path = valid_path("5190");
            beitong(BeitongInput {
                pid: "5191",
                path: &path,
                code: "KP20EB",
                name: "KP20EB",
                identity: IdentitySource::CatalogPid,
                receiver: false,
                transport: Transport::Unknown,
                direct: true,
                input: true,
                shared_triggers: false,
                native_buttons: false,
                facts: Facts::default(),
            })
        };
        assert_eq!(mismatched.model.brand, Brand::Unknown);
        assert_eq!(mismatched.audio.max_channels, 0);

        let absent_table = build("5196", "PG01A", true, true, false, false, Facts::default());
        assert_eq!(absent_table.model.brand, Brand::Beitong);
        assert_eq!(absent_table.model.code.as_deref(), Some("PG01A"));
        assert_eq!(absent_table.model.product_id.as_deref(), Some("5196"));
        assert_eq!(absent_table.model.policy, None);
        assert!(
            absent_table
                .physical
                .positions
                .iter()
                .all(|position| position.presence == Presence::Unknown)
        );
        assert_eq!(absent_table.audio.max_channels, 0);
        assert_eq!(absent_table.audio.relation, AudioRelation::Unknown);
        assert_eq!(absent_table.triggers.vibration, TriggerVibration::Unknown);
        assert_eq!(
            absent_table.triggers.mechanical_resistance,
            TriggerResistance::Unknown
        );
        assert_eq!(absent_table.dsp.nominal_shape, DspShape::Unknown);
        assert_eq!(absent_table.dsp.enabled_output, DspOutput::None);
        assert_eq!(
            absent_table.output.reason,
            Some(OutputReason::UnsupportedProduct)
        );
        assert!(!absent_table.output.application_eligible);
        assert!(!absent_table.native.dual_sense);
    }

    #[test]
    fn evidence_gates_audio_without_erasing_documented_model_positions() {
        let waiting = build("5174", "KP70C", true, false, false, true, Facts::default());
        assert_eq!(present_count(&waiting), 6);
        assert_eq!(waiting.audio.max_channels, 0);
        assert_eq!(available_count(&waiting), 0);
        assert_eq!(waiting.dsp.nominal_shape, DspShape::Six);
        assert_eq!(waiting.dsp.enabled_output, DspOutput::None);
        assert_eq!(waiting.output.reason, Some(OutputReason::InputUnavailable));
        assert!(!waiting.output.application_eligible);
        assert_eq!(waiting.evidence.controller_connection, Connection::Unknown);
        assert!(!waiting.evidence.input_observed);

        let no_control = build("5174", "KP70C", false, false, false, true, Facts::default());
        assert_eq!(
            no_control.output.reason,
            Some(OutputReason::ControlUnavailable)
        );
        assert_eq!(no_control.audio.max_channels, 0);

        let fallback = build("5174", "KP70C", false, true, false, true, Facts::default());
        assert_eq!(present_count(&fallback), 6);
        assert_eq!(fallback.audio.max_channels, 2);
        assert_eq!(available_count(&fallback), 2);
        assert_eq!(
            audio(&fallback, PositionId::LeftShoulder).availability,
            Availability::Unavailable
        );
        assert_eq!(
            audio(&fallback, PositionId::LeftTrigger).availability,
            Availability::Unavailable
        );
        assert_eq!(
            audio(&fallback, PositionId::LeftGrip).availability,
            Availability::Available
        );
        assert!(fallback.output.application_eligible);
        assert_eq!(
            fallback.evidence.controller_connection,
            Connection::Confirmed
        );
        assert!(!fallback.evidence.direct_control);
        assert_eq!(fallback.dsp.nominal_shape, DspShape::Six);
        assert_eq!(fallback.dsp.enabled_output, DspOutput::GripOnly);

        let shared_fallback = build("5158", "KP20D", false, true, false, false, Facts::default());
        assert_eq!(shared_fallback.audio.max_channels, 2);
        assert_eq!(shared_fallback.audio.relation, AudioRelation::Shared);
        assert_eq!(shared_fallback.dsp.enabled_output, DspOutput::GripOnly);
        assert_eq!(shared_fallback.triggers.vibration, TriggerVibration::Shared);

        let standby = build(
            "5174",
            "KP70C",
            true,
            true,
            false,
            true,
            Facts {
                standby: true,
                ..Facts::default()
            },
        );
        assert_eq!(standby.output.reason, Some(OutputReason::Standby));
        assert_eq!(standby.evidence.controller_connection, Connection::Standby);
        assert_eq!(standby.audio.max_channels, 0);
        assert_eq!(standby.dsp.enabled_output, DspOutput::None);

        for facts in [
            Facts {
                unique_physical: false,
                ..Facts::default()
            },
            Facts {
                association_conflict: true,
                ..Facts::default()
            },
        ] {
            let ambiguous = build("5174", "KP70C", true, true, false, true, facts);
            assert_eq!(ambiguous.output.reason, Some(OutputReason::AmbiguousDevice));
            assert_eq!(ambiguous.evidence.physical_binding, Binding::Ambiguous);
            assert_eq!(
                ambiguous.evidence.controller_connection,
                Connection::Unknown
            );
            assert_eq!(ambiguous.audio.max_channels, 0);
            assert!(!ambiguous.output.application_eligible);
        }

        let attached = build(
            "5174",
            "KP70C",
            true,
            true,
            false,
            true,
            Facts {
                session_attached: true,
                ..Facts::default()
            },
        );
        assert_eq!(attached.output.reason, Some(OutputReason::SessionAttached));
        assert!(attached.evidence.session_attached);
        assert_eq!(attached.evidence.controller_connection, Connection::Unknown);
        assert_eq!(attached.audio.max_channels, 0);
        assert_eq!(attached.dsp.enabled_output, DspOutput::None);
    }

    #[test]
    fn mark_session_attached_revokes_audio_and_output_but_keeps_model_facts() {
        let mut device = serde_json::json!({
            "hardwareCapabilities": build("5174", "KP70C", true, true, false, true, Facts::default())
        });
        mark_session_attached(&mut device);
        let dto: HardwareCapabilities =
            serde_json::from_value(device["hardwareCapabilities"].clone()).unwrap();
        assert!(dto.evidence.session_attached);
        assert_eq!(dto.evidence.controller_connection, Connection::Unknown);
        assert_eq!(dto.output.reason, Some(OutputReason::SessionAttached));
        assert!(!dto.output.application_eligible);
        assert!(!dto.output.hardware_verified);
        assert_eq!(dto.audio.max_channels, 0);
        assert!(dto.audio.positions.iter().all(|position| {
            position.availability == Availability::Unavailable && !position.independent
        }));
        assert_eq!(dto.dsp.enabled_output, DspOutput::None);
        assert_eq!(dto.model.code.as_deref(), Some("KP70C"));
        assert_eq!(present_count(&dto), 6);

        let mut candidate = serde_json::json!({
            "hardwareCapabilities": flydigi(true, true, Some("37D7"), Some("2501"))
        });
        mark_session_attached(&mut candidate);
        let candidate: HardwareCapabilities =
            serde_json::from_value(candidate["hardwareCapabilities"].clone()).unwrap();
        assert!(candidate.evidence.session_attached);
        assert_eq!(
            candidate.output.reason,
            Some(OutputReason::ReadonlyCandidate)
        );
        assert!(!candidate.output.application_eligible);
        assert_eq!(candidate.audio.max_channels, 0);

        let mut unsupported = serde_json::json!({
            "hardwareCapabilities": unknown_capabilities(unknown_model(Some("20BC"), Some("5196")))
        });
        mark_session_attached(&mut unsupported);
        let unsupported: HardwareCapabilities =
            serde_json::from_value(unsupported["hardwareCapabilities"].clone()).unwrap();
        assert!(unsupported.evidence.session_attached);
        assert_eq!(
            unsupported.output.reason,
            Some(OutputReason::UnsupportedProduct)
        );
        assert!(!unsupported.output.application_eligible);

        let mut missing = serde_json::json!({"pid": "5174"});
        mark_session_attached(&mut missing);
        assert!(missing.get("hardwareCapabilities").is_none());
    }

    #[test]
    fn apex5_candidate_is_readonly_and_never_infers_extra_vcm_or_output() {
        let observed = flydigi(true, true, Some("37D7"), Some("2501"));
        assert_eq!(observed.model.brand, Brand::Flydigi);
        assert_eq!(observed.model.policy, None);
        assert_eq!(observed.model.code.as_deref(), Some("APEX5"));
        assert_eq!(observed.model.vendor_id.as_deref(), Some("37D7"));
        assert_eq!(observed.model.product_id.as_deref(), Some("2501"));
        assert_eq!(observed.model.identity, IdentitySource::FlydigiVendorPid);
        assert_eq!(observed.physical.positions.len(), 6);
        assert_eq!(present_count(&observed), 4);
        assert_eq!(
            physical(&observed, PositionId::LeftShoulder),
            Presence::Absent
        );
        assert_eq!(physical(&observed, PositionId::LeftGrip), Presence::Present);
        assert_eq!(
            physical(&observed, PositionId::RightGrip),
            Presence::Present
        );
        assert_eq!(
            physical(&observed, PositionId::LeftTrigger),
            Presence::Present
        );
        assert_eq!(
            physical(&observed, PositionId::RightTrigger),
            Presence::Present
        );
        assert_eq!(observed.audio.max_channels, 0);
        assert!(observed.audio.positions.iter().all(|position| {
            position.availability == Availability::Unavailable
                && !position.independent
                && position.effect == HapticEffect::None
        }));
        assert_eq!(observed.audio.relation, AudioRelation::Unknown);
        assert_eq!(observed.triggers.vibration, TriggerVibration::Unknown);
        assert_eq!(
            observed.triggers.mechanical_resistance,
            TriggerResistance::DocumentedIntent
        );
        assert!(!observed.triggers.game_pulse_candidate);
        assert!(!observed.triggers.game_pulse_enabled);
        assert!(!observed.triggers.game_pulse_default_enabled);
        assert_eq!(observed.dsp.nominal_shape, DspShape::DualGripContinuous);
        assert_eq!(observed.dsp.enabled_output, DspOutput::None);
        assert!(!observed.output.application_eligible);
        assert!(!observed.output.hardware_verified);
        assert_eq!(
            observed.output.reason,
            Some(OutputReason::ReadonlyCandidate)
        );
        assert!(observed.evidence.input_observed);
        assert_eq!(observed.evidence.physical_device, Presence::Present);
        assert_eq!(observed.evidence.controller_connection, Connection::Unknown);
        assert_eq!(observed.evidence.transport, Transport::Unknown);
        assert_eq!(observed.evidence.physical_binding, Binding::Unverified);
        assert!(!observed.evidence.direct_control);
        assert!(!observed.evidence.hardware_verified);
        assert!(
            !observed.native.input
                && !observed.native.raw_m
                && !observed.native.gyro
                && !observed.native.dual_sense
                && !observed.native.driver
        );

        let candidate = flydigi(true, false, Some("37D7"), Some("2501"));
        assert!(!candidate.evidence.input_observed);
        assert_eq!(candidate.evidence.physical_device, Presence::Present);
        assert!(!candidate.output.application_eligible);
        assert_eq!(
            candidate.output.reason,
            Some(OutputReason::ReadonlyCandidate)
        );
        assert_eq!(candidate.audio.max_channels, 0);

        let unknown = flydigi(false, true, Some("37D7"), Some("2501"));
        assert_eq!(unknown.model.brand, Brand::Unknown);
        assert!(
            unknown
                .physical
                .positions
                .iter()
                .all(|position| position.presence == Presence::Unknown)
        );
        assert_eq!(unknown.audio.max_channels, 0);
        assert_eq!(
            unknown.output.reason,
            Some(OutputReason::UnsupportedProduct)
        );
        assert!(!unknown.output.application_eligible);
        assert!(!unknown.evidence.input_observed);
    }

    #[test]
    fn all_policy_entries_respect_position_availability_and_never_claim_verification() {
        for entry in capability::capabilities() {
            let pid = format!("{:04X}", entry.pid);
            let dto = build(&pid, "TEST", true, true, false, false, Facts::default());
            assert_eq!(dto.version, 1);
            assert_eq!(
                dto.model.policy,
                Some(match entry.policy {
                    Policy::S6 => ModelPolicy::S6,
                    Policy::F4 => ModelPolicy::F4,
                    Policy::R4 => ModelPolicy::R4,
                    Policy::G4 => ModelPolicy::G4,
                }),
                "{pid}"
            );
            assert!(!dto.output.hardware_verified, "{pid}");
            assert!(!dto.evidence.hardware_verified, "{pid}");
            assert!(!dto.triggers.game_pulse_enabled, "{pid}");
            assert!(!dto.triggers.game_pulse_default_enabled, "{pid}");
            assert_eq!(
                dto.audio.max_channels as usize,
                available_count(&dto),
                "{pid}"
            );
            for position in &dto.audio.positions {
                if position.availability == Availability::Available {
                    assert_eq!(
                        physical(&dto, position.id),
                        Presence::Present,
                        "{pid} {:?}",
                        position.id
                    );
                    if position.kind != PositionKind::Trigger {
                        assert!(position.independent, "{pid} {:?}", position.id);
                    }
                }
                if position.kind == PositionKind::Trigger {
                    let expected = match entry.trigger_kind() {
                        TriggerKind::Force => HapticEffect::Force,
                        TriggerKind::Rumble => HapticEffect::Vibration,
                        TriggerKind::None => HapticEffect::None,
                    };
                    assert_eq!(position.effect, expected, "{pid}");
                    if entry.policy == Policy::R4 {
                        assert!(!position.independent, "{pid}");
                    }
                }
            }
            assert_eq!(dto.output.application_eligible, dto.output.reason.is_none());
            assert!(dto.audio.max_channels <= entry.nominal_channels());
            if entry.policy == Policy::G4 {
                assert_eq!(dto.audio.max_channels, 2, "{pid}");
                assert_eq!(dto.dsp.nominal_shape, DspShape::Four, "{pid}");
                assert_eq!(dto.dsp.enabled_output, DspOutput::GripOnly, "{pid}");
            }
        }
    }
}
