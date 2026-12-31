// SPDX-License-Identifier: GPL-3.0-only
//! Experimental one-pulse wireless APEX5 validation. Never a production route.
//! Independent implementation of V2 protocol facts: OpenFlydigi 94cb58e
//! PROTOCOL.md §7/11 and docs/research/devices.md (actual receiver INFO);
//! SDL release-3.4.0 V2 rumble; ApexSenseBridge #47 actual Windows receiver.
//! A command reply is not proof of physical output or physical neutralization.
use super::*;
use crate::win::direct_grip::{
    DirectGripSession, GripSessionConfig, OutputTransport, SessionGate, SessionState,
};
#[cfg(feature = "lab-receiver-grip")]
use crate::win::direct_grip::{GripOwnerFactory, GripTarget};

const CMD_UID: u8 = 4;
const INPUT_TTL: Duration = Duration::from_millis(250);
#[cfg(feature = "lab-receiver-grip")]
const MAX_ACK_WAIT: Duration = Duration::from_millis(65);
type Uid = [u8; 13];
type ProbeResult<T> = std::result::Result<T, ProbeError>;

#[derive(Clone, Copy, PartialEq, Eq)]
struct ReceiverIdentity(Uid);

fn receiver_info(frame: &[u8; REPORT_BYTES]) -> ProbeResult<()> {
    if frame[..8] != [4, 0x5a, 0xa5, 1, 1, 0, 128, 2] || frame[16..18] != [0x70, 0x45] {
        return Err(error(
            "FLYDIGI_RECEIVER_INFO",
            "not exact connected APEX 5 type 128 wireless (2), FW 7.0.4.5",
        ));
    }
    Ok(())
}
fn uid_request() -> [u8; REPORT_BYTES] {
    let mut f = build_info_request();
    f[3] = CMD_UID;
    f[5] = CMD_UID + 2;
    f
}
fn uid_response(f: &[u8; REPORT_BYTES]) -> ProbeResult<ReceiverIdentity> {
    if f[..6] != [4, 0x5a, 0xa5, CMD_UID, 1, 0] {
        return Err(error("FLYDIGI_RECEIVER_UID", "not a single UID reply"));
    }
    let uid: Uid = f[6..19].try_into().expect("fixed UID size");
    if uid == [0; 13] || uid == [0xff; 13] {
        return Err(error("FLYDIGI_RECEIVER_UID", "missing controller UID"));
    }
    Ok(ReceiverIdentity(uid))
}
// APEX5 receiver zero-only observation: prefix 04 5A A5 12 01 00 00.
// The generic ParseAckData convention does not establish 0x12 semantics.
// Payload byte 0 is a receipt observation, never physical execution evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GripReceipt {
    PayloadZeroUnknown,
    PayloadOneGenericPositive,
    // Observed once for separately tested right-only 26 on this exact receiver.
    PayloadRight26Candidate,
}
impl GripReceipt {
    fn payload(self) -> u8 {
        match self {
            Self::PayloadZeroUnknown => 0,
            Self::PayloadOneGenericPositive => 1,
            Self::PayloadRight26Candidate => 26,
        }
    }
}
fn parse_grip_reply(f: &[u8; REPORT_BYTES], requested: GripLevel) -> ProbeResult<GripReceipt> {
    if f[..6] != [4, 0x5a, 0xa5, 0x12, 1, 0] {
        return Err(error(
            "FLYDIGI_RECEIVER_REPLY_SHAPE",
            "unexpected grip response header, frame count or index",
        ));
    }
    match f[6] {
        0 => Ok(GripReceipt::PayloadZeroUnknown),
        1 => Ok(GripReceipt::PayloadOneGenericPositive),
        26 if requested.left == 0 && requested.right == LOW_LEVEL => {
            Ok(GripReceipt::PayloadRight26Candidate)
        }
        _ => Err(error(
            "FLYDIGI_RECEIVER_REPLY_PAYLOAD",
            "unexpected grip reply payload byte 0",
        )),
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReplyPolicy {
    Strict,
    ExperimentalUnknown,
}
impl ReplyPolicy {
    fn validate(self, receipt: GripReceipt) -> ProbeResult<GripReceipt> {
        if self == Self::Strict && receipt != GripReceipt::PayloadOneGenericPositive {
            return Err(error(
                "FLYDIGI_RECEIVER_ACK",
                "matching grip reply payload0=0, execution unknown; strict pulse refused",
            ));
        }
        Ok(receipt)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PulseReceipts {
    prezero: GripReceipt,
    pulse: GripReceipt,
    zero: GripReceipt,
}

fn changed(a: [u16; 2], b: [u16; 2]) -> bool {
    a.iter().zip(b).any(|(a, b)| a.abs_diff(b) >= 2048)
}

const RECEIVER_IDENTITY_TTL: Duration = Duration::from_millis(500);
#[cfg(feature = "lab-receiver-grip")]
const RECEIVER_IDENTITY_CHECK: Duration = Duration::from_millis(250);
#[cfg(feature = "lab-receiver-grip")]
const RECEIVER_PNP_CHECK: Duration = Duration::from_millis(125);

/// The paired UID is session-local. A stale input, expired identity, changed
/// pairing or revoked monitor permanently closes this session's proof.
struct ContinuityProof {
    uid: ReceiverIdentity,
    identity_at: Instant,
    live: bool,
}
impl ContinuityProof {
    fn new(uid: ReceiverIdentity, identity_at: Instant) -> Self {
        Self {
            uid,
            identity_at,
            live: true,
        }
    }
    fn check(&mut self, now: Instant, input_at: Option<Instant>) -> ProbeResult<()> {
        if !self.live
            || !now
                .checked_duration_since(self.identity_at)
                .is_some_and(|age| age < RECEIVER_IDENTITY_TTL)
            || !input_at
                .and_then(|at| now.checked_duration_since(at))
                .is_some_and(|age| age < INPUT_TTL)
        {
            self.live = false;
            return Err(error(
                "FLYDIGI_RECEIVER_CONTINUITY",
                "receiver input or UID proof expired; do not automatically reopen",
            ));
        }
        Ok(())
    }
    fn renew(
        &mut self,
        uid: ReceiverIdentity,
        now: Instant,
        input_at: Option<Instant>,
    ) -> ProbeResult<()> {
        self.check(now, input_at)?;
        if uid != self.uid {
            self.live = false;
            return Err(error(
                "FLYDIGI_RECEIVER_REPAIRED",
                "same receiver now reports a different physical UID",
            ));
        }
        self.identity_at = now;
        Ok(())
    }
}

/// Session-local, monotonic lease; expired/repaired/stopped sessions can never
/// rearm themselves. A fresh device read is distinct from a fresh audio block.
struct Lease {
    identity: ReceiverIdentity,
    fresh_at: Instant,
    alive: bool,
}
impl Lease {
    fn new(identity: ReceiverIdentity, now: Instant) -> Self {
        Self {
            identity,
            fresh_at: now,
            alive: true,
        }
    }
    fn permits(&mut self, identity: ReceiverIdentity, now: Instant, level: GripLevel) -> bool {
        if !self.alive
            || identity != self.identity
            || now.saturating_duration_since(self.fresh_at) >= INPUT_TTL
        {
            self.alive = false;
            return false;
        }
        level.left <= LOW_LEVEL && level.right <= LOW_LEVEL && (level.left == 0 || level.right == 0)
    }
    // Retained for future continuous owner, not called by production.
    #[allow(dead_code)]
    fn refresh(&mut self, identity: ReceiverIdentity, now: Instant) -> bool {
        if !self.permits(identity, now, GripLevel::ZERO) {
            return false;
        }
        self.fresh_at = now;
        true
    }
    fn stop(&mut self) {
        self.alive = false
    }
}

trait ReceiverIo {
    fn identity(&mut self) -> ProbeResult<ReceiverIdentity>;
    fn awake(&mut self, need_motion: bool) -> ProbeResult<Instant>;
    fn cancelled(&self) -> bool;
    // Real implementation calls authorizer immediately before WriteFile.
    fn grip(
        &mut self,
        level: GripLevel,
        authorize: &mut dyn FnMut(Instant) -> bool,
    ) -> ProbeResult<GripReceipt>;
    fn zero_original(&mut self) -> ProbeResult<GripReceipt>;
    fn wait_until(&mut self, deadline: Instant);
}

/// Fresh, independently observed physical controller. Never assume the
/// receiver's presence or cached data is proof that its pad is awake.
fn prepare<T: ReceiverIo>(io: &mut T) -> ProbeResult<ReceiverIdentity> {
    let id = io.identity()?;
    io.awake(true)?;
    if io.cancelled() {
        return Err(error(
            "FLYDIGI_RECEIVER_CANCELLED",
            "cancelled before any motor report",
        ));
    }
    if io.identity()? != id {
        return Err(error(
            "FLYDIGI_RECEIVER_REPAIRED",
            "controller changed during wake check",
        ));
    }
    let fresh = io.awake(false)?;
    if Instant::now().saturating_duration_since(fresh) >= INPUT_TTL {
        return Err(error("FLYDIGI_RECEIVER_STALE", "mapped input is too old"));
    }
    if io.cancelled() {
        return Err(error(
            "FLYDIGI_RECEIVER_CANCELLED",
            "cancelled before any motor report",
        ));
    }
    Ok(id)
}
/// Separate zero-only stage to capture an actual receiver acknowledgement
/// before anyone authorizes a nonzero pulse. Same identity and awake guards.
fn run_zero_check<T: ReceiverIo>(io: &mut T) -> ProbeResult<GripReceipt> {
    let id = prepare(io)?;
    let receipt = io.grip(GripLevel::ZERO, &mut |_| true)?;
    if io.identity()? != id {
        return Err(error(
            "FLYDIGI_RECEIVER_REPAIRED",
            "controller changed during zero check",
        ));
    }
    if io.cancelled() {
        return Err(error(
            "FLYDIGI_RECEIVER_CANCELLED",
            "zero-only check cancelled; physical stop unverified",
        ));
    }
    Ok(receipt)
}

/// Same orchestration for real lab entry and the offline software replay.
/// No retry, no alternate handle, no trigger/mod/config writes.
fn run_probe<T: ReceiverIo>(io: &mut T, level: GripLevel) -> ProbeResult<PulseReceipts> {
    run_probe_with_policy(io, level, ReplyPolicy::Strict)
}
fn run_probe_with_policy<T: ReceiverIo>(
    io: &mut T,
    level: GripLevel,
    policy: ReplyPolicy,
) -> ProbeResult<PulseReceipts> {
    if level.is_zero()
        || level.left > LOW_LEVEL
        || level.right > LOW_LEVEL
        || (level.left != 0 && level.right != 0)
    {
        return Err(error(
            "FLYDIGI_RECEIVER_LEVEL",
            "one explicit low-amplitude grip side only",
        ));
    }
    let identity = prepare(io)?;
    let prezero = policy.validate(io.grip(GripLevel::ZERO, &mut |_| true)?)?;
    let current = io.identity()?;
    if current != identity {
        return Err(error(
            "FLYDIGI_RECEIVER_REPAIRED",
            "controller changed before output",
        ));
    }
    let fresh = io.awake(false)?;
    let mut lease = Lease::new(identity, fresh);
    if io.cancelled() || !lease.permits(current, Instant::now(), level) {
        return Err(error(
            "FLYDIGI_RECEIVER_STALE",
            "no current input/identity lease",
        ));
    }
    let begun = Instant::now();
    let write = io
        .grip(level, &mut |now| lease.permits(current, now, level))
        .and_then(|receipt| policy.validate(receipt));
    if write.is_ok() {
        io.wait_until(begun + PULSE);
    }
    lease.stop();
    // A failed WriteFile or uncertain/missing ACK can still have actuated.
    // Attempt one neutral command regardless of the nonzero result.
    let zero=io.zero_original().and_then(|receipt|policy.validate(receipt)).map_err(|reason|error(
        "FLYDIGI_RECEIVER_ZERO_UNCONFIRMED",
        format!("zero reply not accepted by mode; physical stop unverified, manually disconnect/power off if still vibrating: {reason}"),
    ))?;
    let pulse = write?;
    if io.cancelled() {
        return Err(error(
            "FLYDIGI_RECEIVER_CANCELLED",
            "cancelled and zero reply observed",
        ));
    }
    if io.identity()? != identity {
        return Err(error(
            "FLYDIGI_RECEIVER_REPAIRED",
            "controller changed; do not restart automatically",
        ));
    }
    Ok(PulseReceipts {
        prezero,
        pulse,
        zero,
    })
}

#[cfg(feature = "lab-receiver-grip")]
mod hardware {
    use super::*;
    use std::sync::{Arc, Mutex};
    use windows::Win32::Devices::HumanInterfaceDevice::{
        HIDP_BUTTON_CAPS, HidP_GetButtonCaps, HidP_GetUsageValue, HidP_MaxUsageListLength,
    };

    const IG_PREFIX: &str = r"\\?\hid#vid_37d7&pid_2501&";
    fn ig_token(v: &str) -> bool {
        let b = v.as_bytes();
        b.len() == 5 && &b[..4] == b"ig_0" && b[4].is_ascii_hexdigit()
    }
    fn ig_id(path: &str) -> Option<(String, String)> {
        let lower = path.to_ascii_lowercase();
        let rest = lower.strip_prefix(IG_PREFIX)?;
        let (group, last) = rest.split_once('#')?;
        if !ig_token(group) {
            return None;
        }
        let tail = last.strip_suffix(HID_CLASS_GUID)?;
        if !valid_instance_tail(tail) {
            return None;
        }
        Some((
            format!(
                r"HID\VID_37D7&PID_2501&{}\{}",
                group.to_ascii_uppercase(),
                tail
            ),
            group.to_owned(),
        ))
    }
    #[cfg(test)]
    #[test]
    fn exact_ig_path_parser_does_not_accept_vendor_or_virtual_collection() {
        let path = format!(r"\\?\hid#vid_37d7&pid_2501&ig_00#example{HID_CLASS_GUID}");
        let (id, group) = ig_id(&path).expect("exact mapped path");
        assert_eq!(id, r"HID\VID_37D7&PID_2501&IG_00\example");
        assert_eq!(group, "ig_00");
        for different in [
            path.replace("ig_00", "ig_10"),
            path.replace("pid_2501", "pid_2502"),
            path.replace("ig_00", "mi_02&col01"),
            path.replace("ig_00", "ig_00&col01"),
            path.replace("#example", "#../other"),
        ] {
            assert!(ig_id(&different).is_none());
        }
    }
    fn node_matches(n: &PnpNode, id: &str, container: Container) -> bool {
        n.id.eq_ignore_ascii_case(id) && n.present && n.started && n.container == Some(container)
    }
    fn open_node(id: &str, container: Container) -> ProbeResult<PnpNode> {
        pnp_node(id)
            .filter(|n| node_matches(n, id, container))
            .ok_or_else(|| {
                error(
                    "FLYDIGI_RECEIVER_PNP",
                    "missing, stopped or mismatched PnP node",
                )
            })
    }
    fn parent(n: &PnpNode) -> ProbeResult<&str> {
        n.parent
            .as_deref()
            .ok_or_else(|| error("FLYDIGI_RECEIVER_PNP", "missing physical parent"))
    }
    fn unique_group(id: &str, prefix: &str) -> bool {
        id.to_ascii_lowercase()
            .strip_prefix(prefix)
            .and_then(|s| s.split_once('\\'))
            .is_some_and(|(g, t)| ig_token(g) && valid_instance_tail(t))
    }
    fn validate_pair(vendor: &str, ig: &str, container: Container) -> ProbeResult<()> {
        validate_cm_target_bus(vendor, &container, RECEIVER_BUS_DESCRIPTION)?;
        let vendor_id = canonical_hid_pnp_id(vendor)
            .ok_or_else(|| error("FLYDIGI_RECEIVER_PATH", "invalid vendor path"))?;
        let v = open_node(&vendor_id, container)?;
        let v_mi = open_node(parent(&v)?, container)?;
        let usb_id = parent(&v_mi)?;
        let (hid_id, group) =
            ig_id(ig).ok_or_else(|| error("FLYDIGI_RECEIVER_IG", "invalid mapped input path"))?;
        // A virtual/same PID or a second IG collection is not a substitute.
        let ids = cm_list_ids(w!("HID"))?
            .into_iter()
            .filter(|id| unique_group(id, r"hid\vid_37d7&pid_2501&"))
            .collect::<Vec<_>>();
        if ids.len() != 1 || !ids[0].eq_ignore_ascii_case(&hid_id) {
            return Err(error("FLYDIGI_RECEIVER_IG", "mapped collection not unique"));
        }
        let hid = open_node(&hid_id, container)?;
        let ig_parent = parent(&hid)?;
        let ig_prefix = format!(r"usb\vid_37d7&pid_2501&{}\{}", group, "");
        if !ig_parent
            .to_ascii_lowercase()
            .strip_prefix(&ig_prefix)
            .is_some_and(valid_instance_tail)
        {
            return Err(error("FLYDIGI_RECEIVER_IG", "wrong USB IG ancestor"));
        }
        let usb_ig = open_node(ig_parent, container)?;
        let mi_id = parent(&usb_ig)?;
        if !mi_id
            .to_ascii_lowercase()
            .strip_prefix(r"usb\vid_37d7&pid_2501&mi_00\")
            .is_some_and(valid_instance_tail)
        {
            return Err(error("FLYDIGI_RECEIVER_IG", "wrong USB MI00 ancestor"));
        }
        let mi = open_node(mi_id, container)?;
        if !parent(&mi)?.eq_ignore_ascii_case(usb_id) {
            return Err(error(
                "FLYDIGI_RECEIVER_IG",
                "mapped and vendor collections are not on same composite parent",
            ));
        }
        let _ = open_node(usb_id, container)?;
        Ok(())
    }
    struct MappedCaps(PHIDP_PREPARSED_DATA);
    impl Drop for MappedCaps {
        fn drop(&mut self) {
            unsafe { HidD_FreePreparsedData(self.0) };
        }
    }
    impl MappedCaps {
        fn inspect(file: &File) -> ProbeResult<Self> {
            let handle = HANDLE(file.as_raw_handle());
            let denied = || {
                error(
                    "FLYDIGI_RECEIVER_IG_CAPS",
                    "not exact previously observed APEX 5 IG report layout",
                )
            };
            let mut attrs = HIDD_ATTRIBUTES {
                Size: size_of::<HIDD_ATTRIBUTES>() as u32,
                ..Default::default()
            };
            if !unsafe { HidD_GetAttributes(handle, &mut attrs) }
                || (attrs.VendorID, attrs.ProductID) != (VENDOR, PRODUCT)
            {
                return Err(denied());
            }
            let mut p = PHIDP_PREPARSED_DATA::default();
            if !unsafe { HidD_GetPreparsedData(handle, &mut p) } {
                return Err(denied());
            }
            let descriptor = Self(p);
            let mut caps = HIDP_CAPS::default();
            if unsafe { HidP_GetCaps(p, &mut caps) } != HIDP_STATUS_SUCCESS
                || (
                    caps.UsagePage,
                    caps.Usage,
                    caps.InputReportByteLength,
                    caps.OutputReportByteLength,
                    caps.FeatureReportByteLength,
                ) != (1, 5, 15, 0, 0)
                || caps.NumberInputButtonCaps != 1
                || caps.NumberInputValueCaps != 6
                || caps.NumberOutputButtonCaps != 0
                || caps.NumberOutputValueCaps != 0
                || caps.NumberFeatureButtonCaps != 0
                || caps.NumberFeatureValueCaps != 0
            {
                return Err(denied());
            }
            let mut b = HIDP_BUTTON_CAPS::default();
            let mut n = 1;
            if unsafe { HidP_GetButtonCaps(HidP_Input, &mut b, &mut n, p) } != HIDP_STATUS_SUCCESS
                || n != 1
                || b.UsagePage != 9
                || b.ReportID != 0
                || !b.IsRange
                || b.IsAlias
                || !b.IsAbsolute
                || b.BitField != 2
                || b.ReportCount != 1
                || b.LinkCollection != 0
                || b.LinkUsage != 5
                || b.LinkUsagePage != 1
                || unsafe { (b.Anonymous.Range.UsageMin, b.Anonymous.Range.UsageMax) } != (1, 10)
                || unsafe { HidP_MaxUsageListLength(HidP_Input, Some(9), p) } != 10
            {
                return Err(denied());
            }
            let mut v = [HIDP_VALUE_CAPS::default(); 6];
            let mut n = 6;
            if unsafe { HidP_GetValueCaps(HidP_Input, v.as_mut_ptr(), &mut n, p) }
                != HIDP_STATUS_SUCCESS
                || n != 6
            {
                return Err(denied());
            }
            for (usage, bits, link, wanted_link_usage, field) in [
                (0x30, 16, 1, 0, 2),
                (0x31, 16, 1, 0, 2),
                (0x32, 16, 3, 0, 2),
                (0x33, 16, 2, 0, 2),
                (0x34, 16, 2, 0, 2),
                (0x39, 4, 0, 5, 0x42),
            ] {
                let mut matches = v
                    .iter()
                    .filter(|c| !c.IsRange && unsafe { c.Anonymous.NotRange.Usage } == usage);
                let c = matches.next().ok_or_else(denied)?;
                if matches.next().is_some()
                    || c.UsagePage != 1
                    || c.ReportID != 0
                    || c.IsAlias
                    || !c.IsAbsolute
                    || c.ReportCount != 1
                    || c.BitSize != bits
                    || c.LinkCollection != link
                    || c.LinkUsagePage != 1
                    || c.LinkUsage != wanted_link_usage
                    || c.BitField != field
                    || (if usage == 0x39 {
                        !c.HasNull || c.LogicalMin != 1 || c.LogicalMax != 8
                    } else {
                        c.HasNull || c.LogicalMin != 0 || !matches!(c.LogicalMax, -1 | 65535)
                    })
                {
                    return Err(denied());
                }
            }
            Ok(descriptor)
        }
        fn axes(&self, report: &[u8; 15]) -> ProbeResult<[u16; 2]> {
            if report[0] != 0 {
                return Err(error(
                    "FLYDIGI_RECEIVER_IG_REPORT",
                    "wrong mapped report ID",
                ));
            }
            let mut axes = [0u16; 2];
            for (i, usage) in [0x30, 0x31].into_iter().enumerate() {
                let mut value = 0u32;
                if unsafe {
                    HidP_GetUsageValue(HidP_Input, 1, Some(1), usage, &mut value, self.0, report)
                } != HIDP_STATUS_SUCCESS
                    || value > u16::MAX as u32
                {
                    return Err(error(
                        "FLYDIGI_RECEIVER_IG_REPORT",
                        "invalid mapped stick value",
                    ));
                }
                axes[i] = value as u16;
            }
            Ok(axes)
        }
    }
    pub(super) struct Owner {
        vendor: File,
        mapped: File,
        vendor_io: OverlappedIo,
        mapped_io: OverlappedIo,
        vendor_path: String,
        mapped_path: String,
        container: Container,
        _lock: ProbeLock,
        last_write: Option<Instant>,
        dirty: bool,
        zero_attempted: bool,
    }
    impl Owner {
        pub(super) fn acquire(path: &str, ig: &str, container: &str) -> ProbeResult<Self> {
            let container = parse_container_hex(container)
                .ok_or_else(|| error("FLYDIGI_RECEIVER_CONTAINER", "invalid nonzero container"))?;
            let lock = ProbeLock::acquire()?;
            validate_pair(path, ig, container)?;
            let vendor = OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OVERLAPPED.0)
                .open(path)
                .map_err(|e| error("FLYDIGI_RECEIVER_OWNER", e.to_string()))?;
            let mapped = OpenOptions::new()
                .read(true)
                .share_mode(3)
                .custom_flags(FILE_FLAG_OVERLAPPED.0)
                .open(ig)
                .map_err(|e| error("FLYDIGI_RECEIVER_INPUT", e.to_string()))?;
            validate_handle(&vendor)?;
            MappedCaps::inspect(&mapped)?;
            validate_pair(path, ig, container)?;
            Ok(Self {
                vendor,
                mapped,
                vendor_io: OverlappedIo::new()?,
                mapped_io: OverlappedIo::new()?,
                vendor_path: path.into(),
                mapped_path: ig.into(),
                container,
                _lock: lock,
                last_write: None,
                dirty: false,
                zero_attempted: false,
            })
        }
        fn revalidate(&self) -> ProbeResult<()> {
            validate_pair(&self.vendor_path, &self.mapped_path, self.container)?;
            validate_handle(&self.vendor)?;
            MappedCaps::inspect(&self.mapped)?;
            Ok(())
        }
        fn flush_vendor(&self) -> ProbeResult<()> {
            if unsafe { HidD_FlushQueue(HANDLE(self.vendor.as_raw_handle())) } {
                Ok(())
            } else {
                Err(error(
                    "FLYDIGI_RECEIVER_QUEUE",
                    "cannot drain queued controller replies",
                ))
            }
        }
        fn response(&mut self, cmd: u8, wait: Duration) -> ProbeResult<[u8; REPORT_BYTES]> {
            let start = Instant::now();
            for _ in 0..256 {
                let remaining = wait.saturating_sub(start.elapsed());
                if remaining.is_zero() {
                    break;
                }
                let f = self.vendor_io.read(
                    HANDLE(self.vendor.as_raw_handle()),
                    remaining.as_millis().max(1) as u32,
                    CANCEL_GRACE_MS,
                )?;
                if f[..4] == [4, 0x5a, 0xa5, cmd] {
                    return Ok(f);
                }
            }
            Err(error(
                "FLYDIGI_RECEIVER_REPLY",
                "no matching command reply in bounded window",
            ))
        }
        fn query(&mut self, frame: [u8; REPORT_BYTES]) -> ProbeResult<[u8; REPORT_BYTES]> {
            self.query_with_budget(frame, Duration::from_millis(500))
        }
        fn query_with_budget(
            &mut self,
            frame: [u8; REPORT_BYTES],
            budget: Duration,
        ) -> ProbeResult<[u8; REPORT_BYTES]> {
            self.flush_vendor()?;
            self.vendor_io.write(
                HANDLE(self.vendor.as_raw_handle()),
                &frame,
                WRITE_WAIT_MS,
                CANCEL_GRACE_MS,
            )?;
            self.response(frame[3], budget)
        }
        fn gap(&self) {
            if let Some(at) = self.last_write {
                thread::sleep(MIN_WRITE_GAP.saturating_sub(at.elapsed()));
            }
        }
        fn transmit(&mut self, level: GripLevel) -> ProbeResult<()> {
            let r = self.vendor_io.write(
                HANDLE(self.vendor.as_raw_handle()),
                &build_grip_frame(level),
                WRITE_WAIT_MS,
                CANCEL_GRACE_MS,
            );
            self.last_write = Some(Instant::now());
            r
        }
        fn grip_reply(&mut self, requested: GripLevel) -> ProbeResult<GripReceipt> {
            let reply = self.response(CMD_GRIP, MAX_ACK_WAIT)?;
            // Only reply frame metadata, never UID or mapped controller input.
            println!(
                "receiver_grip_reply_frames={} index={} payload_byte0={} execution_unknown=yes",
                reply[4], reply[5], reply[6]
            );
            parse_grip_reply(&reply, requested)
        }
        fn clear_once(&mut self) -> ProbeResult<GripReceipt> {
            if self.zero_attempted {
                return Err(error("FLYDIGI_RECEIVER_ZERO", "zero already attempted"));
            }
            self.zero_attempted = true;
            // Original handle only. A queue failure must not suppress the zero
            // attempt, but it precludes attributing any subsequent ACK.
            self.gap();
            validate_handle(&self.vendor)?;
            let drained = self.flush_vendor().is_ok();
            self.transmit(GripLevel::ZERO)?;
            if !drained {
                return Err(error(
                    "FLYDIGI_RECEIVER_ZERO",
                    "zero written, reply correlation unavailable",
                ));
            }
            let reply = self.grip_reply(GripLevel::ZERO)?;
            // No reply proves physical zero, and never retry the original handle.
            // Dirty stays true for an ambiguous receipt; zero_attempted guards Drop.
            if reply == GripReceipt::PayloadOneGenericPositive {
                self.dirty = false;
            }
            Ok(reply)
        }
    }
    impl Drop for Owner {
        fn drop(&mut self) {
            if self.dirty && !self.zero_attempted {
                let _ = self.clear_once();
            }
        }
    }
    impl ReceiverIo for Owner {
        fn identity(&mut self) -> ProbeResult<ReceiverIdentity> {
            self.revalidate()?;
            receiver_info(&self.query(build_info_request())?)?;
            uid_response(&self.query(uid_request())?)
        }
        fn awake(&mut self, need_motion: bool) -> ProbeResult<Instant> {
            self.revalidate()?;
            let caps = MappedCaps::inspect(&self.mapped)?;
            let h = HANDLE(self.mapped.as_raw_handle());
            if !unsafe { HidD_FlushQueue(h) } {
                return Err(error(
                    "FLYDIGI_RECEIVER_INPUT",
                    "cannot clear old mapped samples",
                ));
            }
            let start = Instant::now();
            let timeout = if need_motion {
                Duration::from_secs(3)
            } else {
                Duration::from_millis(150)
            };
            let mut initial = None;
            for _ in 0..4096 {
                if PROBE_CANCELLED.load(Ordering::Acquire) {
                    break;
                }
                let remaining = timeout.saturating_sub(start.elapsed());
                if remaining.is_zero() {
                    break;
                }
                let report = self.mapped_io.read_len::<15>(
                    h,
                    remaining.as_millis().max(1) as u32,
                    CANCEL_GRACE_MS,
                )?;
                let xy = caps.axes(&report)?;
                if !need_motion || initial.is_some_and(|v| changed(v, xy)) {
                    return Ok(Instant::now());
                }
                initial.get_or_insert(xy);
            }
            Err(error(
                "FLYDIGI_RECEIVER_INPUT",
                "no fresh mapped controller input/movement in bounded window",
            ))
        }
        fn cancelled(&self) -> bool {
            PROBE_CANCELLED.load(Ordering::Acquire)
        }
        fn grip(
            &mut self,
            level: GripLevel,
            authorize: &mut dyn FnMut(Instant) -> bool,
        ) -> ProbeResult<GripReceipt> {
            self.gap();
            self.revalidate()?;
            self.flush_vendor()?;
            if !level.is_zero() {
                if self.cancelled()
                    || !authorize(Instant::now())
                    || level.left > LOW_LEVEL
                    || level.right > LOW_LEVEL
                    || (level.left != 0 && level.right != 0)
                {
                    return Err(error(
                        "FLYDIGI_RECEIVER_STALE",
                        "final output authorization expired",
                    ));
                }
                self.dirty = true;
            }
            self.transmit(level)?;
            self.grip_reply(level)
        }
        fn zero_original(&mut self) -> ProbeResult<GripReceipt> {
            self.clear_once()
        }
        fn wait_until(&mut self, deadline: Instant) {
            interruptible_sleep(deadline.saturating_duration_since(Instant::now()))
        }
    }
    struct InputMonitor {
        last: Arc<Mutex<Option<Instant>>>,
        stop: Arc<AtomicBool>,
        thread: Option<thread::JoinHandle<()>>,
    }
    impl InputMonitor {
        fn start(file: File, initial: Instant) -> ProbeResult<Self> {
            let last = Arc::new(Mutex::new(Some(initial)));
            let stop = Arc::new(AtomicBool::new(false));
            let out = Arc::clone(&last);
            let finish = Arc::clone(&stop);
            let t = thread::Builder::new()
                .name("apex5-wireless-readonly".into())
                .spawn(move || {
                    let run = (|| -> ProbeResult<()> {
                        let caps = MappedCaps::inspect(&file)?;
                        let mut io = OverlappedIo::new()?;
                        let h = HANDLE(file.as_raw_handle());
                        while !finish.load(Ordering::Acquire) {
                            // Read only one post-flush sample per bounded interval.
                            // Do not let a cached input backlog renew awake evidence.
                            if !unsafe { HidD_FlushQueue(h) } {
                                return Err(error(
                                    "FLYDIGI_RECEIVER_INPUT",
                                    "mapped monitor queue unavailable",
                                ));
                            }
                            let sample = io.read_len::<15>(h, 100, CANCEL_GRACE_MS)?;
                            caps.axes(&sample)?;
                            if finish.load(Ordering::Acquire) {
                                break;
                            }
                            *out.lock().map_err(|_| {
                                error("FLYDIGI_RECEIVER_INPUT", "monitor state unavailable")
                            })? = Some(Instant::now());
                            thread::sleep(Duration::from_millis(10));
                        }
                        Ok(())
                    })();
                    // Terminal, with no reopen/retry even after a new sample.
                    if let Ok(mut value) = out.lock() {
                        *value = None;
                    }
                    if let Err(e) = run {
                        eprintln!("FLYDIGI_RECEIVER_MONITOR_STOP: {e}");
                    }
                })
                .map_err(|e| error("FLYDIGI_RECEIVER_MONITOR", e.to_string()))?;
            Ok(Self {
                last,
                stop,
                thread: Some(t),
            })
        }
        fn latest(&self) -> Option<Instant> {
            self.last.lock().ok().and_then(|v| *v)
        }
    }
    impl Drop for InputMonitor {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    /// Same physical receiver owner as the one-pulse lab; audio never waits
    /// for a per-grip response. Fresh input is monitored on a cloned read-only
    /// handle, while vendor identity exchanges/timed writes remain serialized.
    pub(in crate::win) struct ContinuousOwner {
        owner: Owner,
        monitor: Option<InputMonitor>,
        proof: Option<ContinuityProof>,
        last_pnp: Option<Instant>,
    }
    impl ContinuousOwner {
        pub(super) fn new(owner: Owner) -> Self {
            Self {
                owner,
                monitor: None,
                proof: None,
                last_pnp: None,
            }
        }
        fn basic_health(&mut self) -> ProbeResult<()> {
            let input = self.monitor.as_ref().and_then(InputMonitor::latest);
            // Capture "now" after sampling the monitor so a concurrent fresh
            // report cannot look like a time-travel/future sample.
            let now = Instant::now();
            self.proof
                .as_mut()
                .ok_or_else(|| error("FLYDIGI_RECEIVER_CONTINUITY", "no verified owner lease"))?
                .check(now, input)
        }
        fn verify_periodic(&mut self) -> ProbeResult<()> {
            self.basic_health()?;
            let now = Instant::now();
            if self
                .last_pnp
                .is_none_or(|at| now.saturating_duration_since(at) >= RECEIVER_PNP_CHECK)
            {
                self.owner.revalidate()?;
                self.last_pnp = Some(Instant::now());
            }
            let proof = self.proof.as_ref().expect("basic health requires proof");
            if Instant::now().saturating_duration_since(proof.identity_at)
                >= RECEIVER_IDENTITY_CHECK
            {
                // Shorter budget than operator setup, and never retry. A slow
                // response invalidates source freshness before final auth.
                receiver_info(
                    &self
                        .owner
                        .query_with_budget(build_info_request(), MAX_ACK_WAIT)?,
                )?;
                let uid =
                    uid_response(&self.owner.query_with_budget(uid_request(), MAX_ACK_WAIT)?)?;
                let input = self.monitor.as_ref().and_then(InputMonitor::latest);
                self.proof.as_mut().expect("same verified session").renew(
                    uid,
                    Instant::now(),
                    input,
                )?;
            }
            self.basic_health()
        }
        fn zero_original_handle(&mut self) -> ProbeResult<()> {
            // Exactly one submission attempt after possible nonzero. A
            // successful USB write does not prove RF delivery or physical stop.
            if self.owner.zero_attempted {
                return Err(error(
                    "FLYDIGI_RECEIVER_ZERO",
                    "original owner zero already attempted; physical stop unverified",
                ));
            }
            self.owner.zero_attempted = true;
            self.owner.gap();
            validate_handle(&self.owner.vendor)?;
            self.owner.transmit(GripLevel::ZERO)?;
            self.owner.dirty = false;
            Ok(())
        }
    }
    impl Drop for ContinuousOwner {
        fn drop(&mut self) {
            if self.owner.dirty && !self.owner.zero_attempted {
                let _ = self.zero_original_handle();
            }
        }
    }
    impl OutputTransport for ContinuousOwner {
        fn verify_info(&mut self) -> ProbeResult<DeviceInfo> {
            if self.proof.is_some() {
                return Err(error(
                    "FLYDIGI_RECEIVER_CONTINUITY",
                    "owner cannot be rearmed",
                ));
            }
            let uid = prepare(&mut self.owner)?;
            // Use the observed zero-only matching layout to qualify this
            // initial owner, not an ACK claim of physical motor stop.
            self.owner.grip(GripLevel::ZERO, &mut |_| true)?;
            if self.owner.identity()? != uid {
                return Err(error(
                    "FLYDIGI_RECEIVER_REPAIRED",
                    "controller changed after prezero",
                ));
            }
            let identity_at = Instant::now();
            let fresh = self.owner.awake(false)?;
            let map = self
                .owner
                .mapped
                .try_clone()
                .map_err(|e| error("FLYDIGI_RECEIVER_MONITOR", e.to_string()))?;
            self.monitor = Some(InputMonitor::start(map, fresh)?);
            self.proof = Some(ContinuityProof::new(uid, identity_at));
            self.last_pnp = Some(Instant::now());
            self.basic_health()?;
            Ok(DeviceInfo {
                device_type: 128,
                model: "Apex 5 wireless validation",
                firmware: [7, 0, 4, 5],
            })
        }
        fn revalidate(&mut self) -> ProbeResult<()> {
            self.verify_periodic()
        }
        fn health(&mut self, _now: Instant) -> ProbeResult<()> {
            self.basic_health()
        }
        fn write_grip(&mut self, level: GripLevel, now: Instant) -> ProbeResult<Instant> {
            if !level.is_zero() {
                return Err(error(
                    "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                    "receiver nonzero requires final source and host authorization",
                ));
            }
            self.zero_original_handle()?;
            Ok(Instant::now().max(now))
        }
        fn write_grip_authorized(
            &mut self,
            level: GripLevel,
            now: Instant,
            authorize: &mut dyn FnMut() -> bool,
        ) -> ProbeResult<Instant> {
            if level.is_zero() {
                return self.write_grip(level, now);
            }
            if level.left > LOW_LEVEL || level.right > LOW_LEVEL {
                return Err(error(
                    "FLYDIGI_RECEIVER_LEVEL",
                    "wireless validation cap exceeded",
                ));
            }
            self.owner.gap();
            self.verify_periodic()?;
            // All blocking receiver checks occur before this final callback;
            // stale source/lease cannot be renewed by a delayed vendor reply.
            if !authorize() {
                return Err(error(
                    "FLYDIGI_GRIP_AUTHORIZATION_REVOKED",
                    "receiver final source/host authority revoked",
                ));
            }
            // The final host callback can itself wait on shared settings.
            // Re-check cheap physical freshness without another blocking query.
            self.basic_health()?;
            self.owner.dirty = true;
            self.owner.zero_attempted = false;
            self.owner.transmit(level)?;
            Ok(Instant::now().max(now))
        }
        fn emergency_zero(&mut self) -> ProbeResult<()> {
            self.zero_original_handle()
        }
    }
}

#[cfg(feature = "lab-receiver-grip")]
pub(in crate::win) struct ReceiverFactory<'a> {
    mapped: &'a str,
}
#[cfg(feature = "lab-receiver-grip")]
impl<'a> ReceiverFactory<'a> {
    pub(in crate::win) fn new(mapped: &'a str) -> Self {
        Self { mapped }
    }
}
#[cfg(feature = "lab-receiver-grip")]
impl GripOwnerFactory for ReceiverFactory<'_> {
    type Owner = hardware::ContinuousOwner;
    fn open(&mut self, target: &GripTarget) -> ProbeResult<Self::Owner> {
        Ok(hardware::ContinuousOwner::new(hardware::Owner::acquire(
            &target.path,
            self.mapped,
            &target.container_hex,
        )?))
    }
}

/// Pure transport underneath the actual production DSP/grip-session state
/// machine. No Windows HID, audio capture or real host lease is opened here.
struct MockContinuous {
    shared: std::sync::Arc<std::sync::Mutex<MockRadio>>,
}
struct MockRadio {
    proof: ContinuityProof,
    uid: ReceiverIdentity,
    now: Instant,
    input_at: Option<Instant>,
    writes: Vec<GripLevel>,
    zero_attempts: usize,
}
impl MockContinuous {
    fn new(now: Instant) -> Self {
        let uid = ReceiverIdentity([42; 13]);
        Self {
            shared: std::sync::Arc::new(std::sync::Mutex::new(MockRadio {
                proof: ContinuityProof::new(uid, now),
                uid,
                now,
                input_at: Some(now),
                writes: vec![],
                zero_attempts: 0,
            })),
        }
    }
}
impl OutputTransport for MockContinuous {
    fn verify_info(&mut self) -> ProbeResult<DeviceInfo> {
        Ok(DeviceInfo {
            device_type: 128,
            model: "synthetic receiver",
            firmware: [7, 0, 4, 5],
        })
    }
    fn health(&mut self, now: Instant) -> ProbeResult<()> {
        let mut radio = self.shared.lock().expect("fake receiver");
        radio.now = now;
        let sample = radio.input_at;
        radio.proof.check(now, sample)
    }
    fn revalidate(&mut self) -> ProbeResult<()> {
        let mut radio = self.shared.lock().expect("fake receiver");
        let (now, sample, uid) = (radio.now, radio.input_at, radio.uid);
        radio.proof.renew(uid, now, sample)
    }
    fn write_grip(&mut self, level: GripLevel, now: Instant) -> ProbeResult<Instant> {
        let mut radio = self.shared.lock().expect("fake receiver");
        radio.writes.push(level);
        if level.is_zero() {
            radio.zero_attempts += 1;
        }
        Ok(now)
    }
    fn emergency_zero(&mut self) -> ProbeResult<()> {
        let mut radio = self.shared.lock().expect("fake receiver");
        radio.zero_attempts += 1;
        radio.writes.push(GripLevel::ZERO);
        Ok(())
    }
}
fn offline_continuous_self_test() -> ProbeResult<()> {
    let fail = || {
        error(
            "FLYDIGI_RECEIVER_SELFTEST",
            "synthetic receiver/session invariant failed",
        )
    };
    let gate = SessionGate {
        audio_started: true,
        grip_enabled: true,
        source_pure: false,
        session_name_valid: true,
        parent_alive: true,
        host_lease_valid: true,
        endpoint_generation: 1,
    };
    let config = GripSessionConfig {
        max_level: LOW_LEVEL,
        ..Default::default()
    };
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    let make = || -> ProbeResult<_> {
        let mock = MockContinuous::new(t);
        let state = mock.shared.clone();
        let grip = DirectGripSession::start_with_owner(mock, gate, config, t)?;
        Ok((grip, state))
    };
    let (mut s, radio) = make()?;
    // Synthetic quantized left/right DSP output reaches the same paced
    // session as real audio. Cap, overwrite latest, stop priority, no rearm.
    s.on_quantized_authorized(at(0), 255, 8, true, &mut || true);
    s.on_quantized_authorized(at(10), 7, 255, true, &mut || true);
    if radio.lock().unwrap().writes != [GripLevel::new(LOW_LEVEL, 8)] {
        return Err(fail());
    }
    radio.lock().unwrap().input_at = Some(at(50));
    s.host_heartbeat(at(50));
    s.on_quantized_authorized(at(50), 5, 100, true, &mut || true);
    if radio.lock().unwrap().writes != [GripLevel::new(LOW_LEVEL, 8), GripLevel::new(5, LOW_LEVEL)]
    {
        return Err(fail());
    }
    radio.lock().unwrap().input_at = None;
    s.on_quantized_authorized(at(51), 255, 255, true, &mut || true);
    if s.state() != SessionState::Faulted || radio.lock().unwrap().zero_attempts != 1 {
        return Err(fail());
    }
    radio.lock().unwrap().input_at = Some(at(60));
    s.on_quantized_authorized(at(60), 26, 26, true, &mut || true);
    s.stop(at(70));
    if radio.lock().unwrap().writes
        != [
            GripLevel::new(LOW_LEVEL, 8),
            GripLevel::new(5, LOW_LEVEL),
            GripLevel::ZERO,
        ]
    {
        return Err(fail());
    }

    let (mut s, radio) = make()?;
    s.on_quantized_authorized(t, 26, 0, true, &mut || true);
    radio.lock().unwrap().input_at = Some(at(50));
    s.on_quantized_authorized(at(50), 0, 26, true, &mut || false);
    let mut revoked = gate;
    revoked.host_lease_valid = false;
    s.update_gate(at(51), revoked);
    s.on_quantized_authorized(at(60), 26, 26, true, &mut || true);
    if radio.lock().unwrap().writes != [GripLevel::new(26, 0), GripLevel::ZERO]
        || s.state() != SessionState::Stopped
    {
        return Err(fail());
    }

    let (mut s, radio) = make()?;
    s.on_quantized_authorized(t, 0, 26, true, &mut || true);
    {
        let mut radio = radio.lock().unwrap();
        radio.uid = ReceiverIdentity([43; 13]);
        radio.input_at = Some(at(50));
    }
    s.on_quantized_authorized(at(50), 26, 26, true, &mut || true);
    if s.state() != SessionState::Faulted
        || radio.lock().unwrap().writes != [GripLevel::new(0, 26), GripLevel::ZERO]
    {
        return Err(fail());
    }

    let (mut s, radio) = make()?;
    s.on_quantized_authorized(t, 26, 26, true, &mut || true);
    radio.lock().unwrap().input_at = Some(at(501));
    s.host_heartbeat(at(501));
    s.on_quantized_authorized(at(501), 26, 26, true, &mut || true);
    if s.state() != SessionState::Faulted || radio.lock().unwrap().zero_attempts != 1 {
        return Err(fail());
    }
    Ok(())
}

#[cfg(feature = "lab-receiver-grip")]
pub(in crate::win) fn continuous_software_self_test() -> super::super::Result<()> {
    offline_continuous_self_test()?;
    println!("receiver_continuous_selftest=passed hardware=false");
    Ok(())
}

/// Software fake is exercised by the same CLI dispatch and orchestration as
/// the real feature build. No fake DTO can ever reach the hardware path.
#[cfg(any(test, feature = "lab-receiver-grip"))]
struct Fake {
    uid: ReceiverIdentity,
    ids: u32,
    repair: bool,
    stale: bool,
    no_motion: bool,
    fail_pre: bool,
    fail_pulse: bool,
    fail_zero: bool,
    pre_receipt: GripReceipt,
    pulse_receipt: GripReceipt,
    zero_receipt: GripReceipt,
    cancelled: bool,
    writes: Vec<GripLevel>,
}
impl Default for Fake {
    fn default() -> Self {
        Self {
            uid: ReceiverIdentity([7; 13]),
            ids: 0,
            repair: false,
            stale: false,
            no_motion: false,
            fail_pre: false,
            fail_pulse: false,
            fail_zero: false,
            pre_receipt: GripReceipt::PayloadOneGenericPositive,
            pulse_receipt: GripReceipt::PayloadOneGenericPositive,
            zero_receipt: GripReceipt::PayloadOneGenericPositive,
            cancelled: false,
            writes: vec![],
        }
    }
}
impl ReceiverIo for Fake {
    fn identity(&mut self) -> ProbeResult<ReceiverIdentity> {
        self.ids += 1;
        Ok(if self.repair && self.ids > 1 {
            ReceiverIdentity([8; 13])
        } else {
            self.uid
        })
    }
    fn awake(&mut self, need_motion: bool) -> ProbeResult<Instant> {
        if need_motion && self.no_motion {
            return Err(error("MOCK_NO_MOTION", ""));
        }
        Ok(if !need_motion && self.stale {
            Instant::now() - INPUT_TTL
        } else {
            Instant::now()
        })
    }
    fn cancelled(&self) -> bool {
        self.cancelled
    }
    fn grip(
        &mut self,
        l: GripLevel,
        allow: &mut dyn FnMut(Instant) -> bool,
    ) -> ProbeResult<GripReceipt> {
        if !allow(Instant::now()) {
            return Err(error("MOCK_AUTH", ""));
        }
        self.writes.push(l);
        if l.is_zero() && self.fail_pre || !l.is_zero() && self.fail_pulse {
            return Err(error("MOCK_ACK", ""));
        }
        Ok(if l.is_zero() {
            self.pre_receipt
        } else {
            self.pulse_receipt
        })
    }
    fn zero_original(&mut self) -> ProbeResult<GripReceipt> {
        self.writes.push(GripLevel::ZERO);
        if self.fail_zero {
            Err(error("MOCK_ZERO", ""))
        } else {
            Ok(self.zero_receipt)
        }
    }
    fn wait_until(&mut self, _: Instant) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LabAction {
    Zero,
    Strict(GripLevel),
    Experimental(GripLevel),
}
fn parse_action(args: &[String]) -> ProbeResult<LabAction> {
    let action = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["zero", "--confirm-wireless-zero-check"] => LabAction::Zero,
        ["left", "--confirm-wireless-low-pulse"] => LabAction::Strict(GripLevel::new(LOW_LEVEL, 0)),
        ["right", "--confirm-wireless-low-pulse"] => {
            LabAction::Strict(GripLevel::new(0, LOW_LEVEL))
        }
        [
            "experimental-left",
            "--acknowledge-unknown-reply",
            "--confirm-wireless-experimental-low-pulse",
        ] => LabAction::Experimental(GripLevel::new(LOW_LEVEL, 0)),
        [
            "experimental-right",
            "--acknowledge-unknown-reply",
            "--confirm-wireless-experimental-low-pulse",
        ] => LabAction::Experimental(GripLevel::new(0, LOW_LEVEL)),
        _ => {
            return Err(error(
                "FLYDIGI_RECEIVER_AUTHORIZATION",
                "exact zero, strict one-side, or experimental one-side with both independent confirmations required",
            ));
        }
    };
    Ok(action)
}

#[cfg(feature = "lab-receiver-grip")]
pub(in crate::win) fn cli(args: &[String]) -> super::super::Result<()> {
    if args == ["--software-self-test"] {
        let mut io = Fake::default();
        let left = GripLevel::new(LOW_LEVEL, 0);
        let mut unknown = Fake {
            pre_receipt: GripReceipt::PayloadZeroUnknown,
            pulse_receipt: GripReceipt::PayloadZeroUnknown,
            zero_receipt: GripReceipt::PayloadZeroUnknown,
            ..Default::default()
        };
        let mut zero_only = Fake {
            pre_receipt: GripReceipt::PayloadZeroUnknown,
            ..Default::default()
        };
        if run_probe(&mut io, left).is_ok()
            && io.writes == [GripLevel::ZERO, left, GripLevel::ZERO]
            && run_probe_with_policy(&mut unknown, left, ReplyPolicy::ExperimentalUnknown).is_ok()
            && unknown.writes == [GripLevel::ZERO, left, GripLevel::ZERO]
            && run_zero_check(&mut zero_only) == Ok(GripReceipt::PayloadZeroUnknown)
            && zero_only.writes == [GripLevel::ZERO]
        {
            println!("receiver_lab_selftest=passed hardware=false");
            return Ok(());
        }
        return Err("wireless lab self-test failure".into());
    }
    let [path, ig, container, mode @ ..] = args else {
        return Err("Usage: --flydigi-receiver-grip-probe-v1 <vendor path> <mapped IG path> <container hex> zero --confirm-wireless-zero-check OR left|right --confirm-wireless-low-pulse OR experimental-left|experimental-right --acknowledge-unknown-reply --confirm-wireless-experimental-low-pulse".into());
    };
    let action = parse_action(mode)?;
    let _cancel = CancelGuard::install()?;
    let mut io = hardware::Owner::acquire(path, ig, container)?;
    println!(
        "Wireless lab: move the left stick now and keep moving until this check finishes. No trigger writes."
    );
    match action {
        LabAction::Zero => {
            let r = run_zero_check(&mut io)?;
            println!(
                "receiver_lab_zero_only=yes matching_reply=yes reply_payload_byte0={} execution_unknown=yes physical_stop_verified=no nonzero_sent=no",
                r.payload()
            );
        }
        LabAction::Strict(level) | LabAction::Experimental(level) => {
            let (receipts, mode) = match action {
                LabAction::Strict(_) => (run_probe(&mut io, level)?, "strict"),
                LabAction::Experimental(_) => (
                    run_probe_with_policy(&mut io, level, ReplyPolicy::ExperimentalUnknown)?,
                    "experimental_unknown_reply",
                ),
                LabAction::Zero => unreachable!(),
            };
            println!(
                "receiver_lab_mode={} matching_replies=yes prezero_payload_byte0={} pulse_payload_byte0={} zero_payload_byte0={} execution_unknown=yes physical_output_verified=no physical_stop_verified=no automatic_restart=no",
                mode,
                receipts.prezero.payload(),
                receipts.pulse.payload(),
                receipts.zero.payload()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn continuous_receiver_session_latest_only_rejects_loss_and_revocation() {
        offline_continuous_self_test().unwrap();
    }
    #[test]
    fn exact_receiver_info_uid_ack_and_motion() {
        let mut info = [0u8; 32];
        info[..8].copy_from_slice(&[4, 0x5a, 0xa5, 1, 1, 0, 128, 2]);
        info[16..18].copy_from_slice(&[0x70, 0x45]);
        receiver_info(&info).unwrap();
        for (at, byte) in [(7, 1), (7, 0), (6, 149), (17, 0x46), (4, 2)] {
            let mut bad = info;
            bad[at] = byte;
            assert!(receiver_info(&bad).is_err());
        }
        assert!(
            parse_info(&info).is_err(),
            "wired route must still reject receiver"
        );
        assert_eq!(&uid_request()[..6], &[3, 0x5a, 0xa5, 4, 2, 6]);
        let mut uid = [0u8; 32];
        uid[..6].copy_from_slice(&[4, 0x5a, 0xa5, 4, 1, 0]);
        assert!(uid_response(&uid).is_err());
        uid[8] = 77;
        assert!(uid_response(&uid).is_ok());
        let mut a = [0u8; 32];
        a[..7].copy_from_slice(&[4, 0x5a, 0xa5, 0x12, 1, 0, 1]);
        assert_eq!(
            parse_grip_reply(&a, GripLevel::ZERO).unwrap(),
            GripReceipt::PayloadOneGenericPositive
        );
        a[6] = 0;
        let unknown = parse_grip_reply(&a, GripLevel::ZERO).unwrap();
        assert_eq!(unknown, GripReceipt::PayloadZeroUnknown);
        assert_eq!(unknown.payload(), 0);
        assert!(ReplyPolicy::Strict.validate(unknown).is_err());
        assert_eq!(
            ReplyPolicy::ExperimentalUnknown.validate(unknown),
            Ok(unknown)
        );
        for (at, value) in [
            (0, 3),
            (1, 0),
            (2, 0),
            (3, 0xef),
            (4, 2),
            (5, 1),
            (6, 2),
            (6, 255),
        ] {
            let mut wrong = a;
            wrong[at] = value;
            assert!(parse_grip_reply(&wrong, GripLevel::ZERO).is_err());
        }
        a[6] = 26;
        assert_eq!(
            parse_grip_reply(&a, GripLevel::new(0, LOW_LEVEL)),
            Ok(GripReceipt::PayloadRight26Candidate)
        );
        assert!(parse_grip_reply(&a, GripLevel::ZERO).is_err());
        assert!(parse_grip_reply(&a, GripLevel::new(LOW_LEVEL, 0)).is_err());
        assert!(parse_grip_reply(&a, GripLevel::new(0, 25)).is_err());
        let to_args = |a: &[&str]| a.iter().map(|v| v.to_string()).collect::<Vec<_>>();
        let flags = [
            "experimental-left",
            "--acknowledge-unknown-reply",
            "--confirm-wireless-experimental-low-pulse",
        ];
        assert_eq!(
            parse_action(&to_args(&flags)),
            Ok(LabAction::Experimental(GripLevel::new(LOW_LEVEL, 0)))
        );
        assert!(parse_action(&to_args(&flags[..2])).is_err());
        assert!(parse_action(&to_args(&[flags[0], flags[2]])).is_err());
        assert!(parse_action(&to_args(&["left", flags[1], flags[2]])).is_err());
        assert!(parse_action(&to_args(&["experimental-both", flags[1], flags[2]])).is_err());
        assert_eq!(
            parse_action(&to_args(&["zero", "--confirm-wireless-zero-check"])),
            Ok(LabAction::Zero)
        );
        assert!(!changed([100, 100], [101, 99]));
        assert!(changed([100, 100], [5000, 100]));
    }
    #[test]
    fn lease_rejects_stale_identity_and_never_rearms() {
        let identity = ReceiverIdentity([1; 13]);
        let now = Instant::now();
        let mut lease = Lease::new(identity, now);
        assert!(lease.permits(identity, now, GripLevel::new(LOW_LEVEL, 0)));
        assert!(!lease.permits(identity, now, GripLevel::new(LOW_LEVEL + 1, 0)));
        assert!(!lease.permits(identity, now, GripLevel::new(1, 1)));
        assert!(lease.refresh(identity, now + Duration::from_millis(100)));
        assert!(!lease.permits(
            identity,
            now + Duration::from_millis(350),
            GripLevel::new(0, 1)
        ));
        assert!(!lease.refresh(identity, now + Duration::from_millis(351)));
        let mut lease = Lease::new(identity, now);
        assert!(!lease.refresh(ReceiverIdentity([2; 13]), now));
        assert!(!lease.refresh(identity, now));
        let mut lease = Lease::new(identity, now);
        lease.stop();
        assert!(!lease.permits(identity, now, GripLevel::new(0, 1)));
    }
    #[test]
    fn offline_latest_grip_pacing_and_receiver_lease_expiry_neutralize_once() {
        let id = ReceiverIdentity([1; 13]);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut lease = Lease::new(id, start);
        let mut pacer = GripPacer::new();
        let left = GripLevel::new(LOW_LEVEL, 0);
        let right = GripLevel::new(0, LOW_LEVEL);
        assert!(lease.permits(id, at(0), left));
        assert_eq!(pacer.drive(at(0), left), Some(left));
        assert_eq!(pacer.drive(at(10), right), None);
        assert!(lease.refresh(id, at(45)));
        assert_eq!(pacer.next(at(50)), Some(right));
        assert_eq!(pacer.drive(at(55), left), None);
        assert!(!lease.permits(id, at(295), left));
        assert_eq!(pacer.stop(at(295)), Some(GripLevel::ZERO));
        assert_eq!(pacer.next(at(345)), None);
        assert!(!lease.refresh(id, at(345)));
        assert!(!lease.permits(ReceiverIdentity([2; 13]), at(400), right));
    }
    #[test]
    fn same_receiver_lab_flow_handles_both_sides_and_failures() {
        let left = GripLevel::new(LOW_LEVEL, 0);
        let mut zero_only = Fake::default();
        run_zero_check(&mut zero_only).unwrap();
        assert_eq!(zero_only.writes, [GripLevel::ZERO]);
        let unknown = GripReceipt::PayloadZeroUnknown;
        let mut zero_unknown = Fake {
            pre_receipt: unknown,
            ..Default::default()
        };
        assert_eq!(run_zero_check(&mut zero_unknown), Ok(unknown));
        assert_eq!(zero_unknown.writes, [GripLevel::ZERO]);
        let mut strict_pre = Fake {
            pre_receipt: unknown,
            ..Default::default()
        };
        assert!(run_probe(&mut strict_pre, left).is_err());
        assert_eq!(
            strict_pre.writes,
            [GripLevel::ZERO],
            "strict path never writes nonzero after ambiguous prezero"
        );
        for mut strict in [
            Fake {
                pulse_receipt: unknown,
                ..Default::default()
            },
            Fake {
                zero_receipt: unknown,
                ..Default::default()
            },
        ] {
            assert!(run_probe(&mut strict, left).is_err());
            assert_eq!(strict.writes, [GripLevel::ZERO, left, GripLevel::ZERO]);
        }
        for level in [left, GripLevel::new(0, LOW_LEVEL)] {
            let mut experimental = Fake {
                pre_receipt: unknown,
                pulse_receipt: unknown,
                zero_receipt: unknown,
                ..Default::default()
            };
            assert_eq!(
                run_probe_with_policy(&mut experimental, level, ReplyPolicy::ExperimentalUnknown),
                Ok(PulseReceipts {
                    prezero: unknown,
                    pulse: unknown,
                    zero: unknown
                })
            );
            assert_eq!(
                experimental.writes,
                [GripLevel::ZERO, level, GripLevel::ZERO]
            );
        }
        for mut fail in [
            Fake {
                no_motion: true,
                ..Default::default()
            },
            Fake {
                stale: true,
                ..Default::default()
            },
            Fake {
                repair: true,
                ..Default::default()
            },
            Fake {
                cancelled: true,
                ..Default::default()
            },
            Fake {
                fail_pre: true,
                ..Default::default()
            },
        ] {
            assert!(
                run_probe_with_policy(&mut fail, left, ReplyPolicy::ExperimentalUnknown).is_err()
            );
            assert!(fail.writes.iter().all(|l| l.is_zero()));
        }
        for mut fail in [
            Fake {
                fail_pulse: true,
                ..Default::default()
            },
            Fake {
                fail_zero: true,
                ..Default::default()
            },
        ] {
            assert!(
                run_probe_with_policy(&mut fail, left, ReplyPolicy::ExperimentalUnknown).is_err()
            );
            assert_eq!(fail.writes, [GripLevel::ZERO, left, GripLevel::ZERO]);
        }
        let mut repaired = Fake {
            repair: true,
            ..Default::default()
        };
        assert!(run_zero_check(&mut repaired).is_err());
        assert!(repaired.writes.is_empty());
        let mut bad_ack = Fake {
            fail_pre: true,
            ..Default::default()
        };
        assert!(run_zero_check(&mut bad_ack).is_err());
        assert_eq!(bad_ack.writes, [GripLevel::ZERO]);
        for level in [left, GripLevel::new(0, LOW_LEVEL)] {
            let mut io = Fake::default();
            run_probe(&mut io, level).unwrap();
            assert_eq!(io.writes, [GripLevel::ZERO, level, GripLevel::ZERO]);
        }
        for mut io in [
            Fake {
                no_motion: true,
                ..Default::default()
            },
            Fake {
                stale: true,
                ..Default::default()
            },
            Fake {
                repair: true,
                ..Default::default()
            },
            Fake {
                cancelled: true,
                ..Default::default()
            },
            Fake {
                fail_pre: true,
                ..Default::default()
            },
        ] {
            assert!(run_probe(&mut io, left).is_err());
            assert!(io.writes.iter().all(|l| l.is_zero()));
        }
        for mut io in [
            Fake {
                fail_pulse: true,
                ..Default::default()
            },
            Fake {
                fail_zero: true,
                ..Default::default()
            },
        ] {
            assert!(run_probe(&mut io, left).is_err());
            assert_eq!(io.writes, [GripLevel::ZERO, left, GripLevel::ZERO]);
        }
    }
}
