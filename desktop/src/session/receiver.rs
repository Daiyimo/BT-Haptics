// SPDX-License-Identifier: GPL-3.0-only
//! Receiver-only: a one-use confirmation is bound to the actual scanned receiver,
//! its arrival generation, the source and (when relevant) the process birth.
//! Lab and process-session grants are separately stored and typed.
use super::*;

#[derive(Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selection {
    device_id: String,
    audio_source_scope: String,
    audio_process_id: Option<String>,
}
impl Selection {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.device_id.len() == 64
                && self.device_id.bytes().all(|b| b.is_ascii_hexdigit())
                && match (
                    self.audio_source_scope.as_str(),
                    self.audio_process_id.as_deref()
                ) {
                    ("system", None) => true,
                    ("process", Some(target)) => parse_game_identity(target).is_some(),
                    _ => false,
                },
            config::invalid("仅可明确选择系统音频或带启动时间的单一进程。")
        );
        Ok(())
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Approval {
    selection: Selection,
    confirmation: String,
}

fn fingerprint(d: &Value) -> Value {
    json!([
        d["id"],
        d["containerId"],
        d["path"],
        d["mappedPath"],
        d["receiverArrival"]
    ])
}
pub(super) struct Pending {
    confirmation: Uuid,
    selection: Selection,
    identity: Value,
    issued: Instant,
}
impl Pending {
    fn new(selection: Selection, device: &Value, now: Instant) -> Self {
        Self {
            confirmation: Uuid::new_v4(),
            selection,
            identity: fingerprint(device),
            issued: now,
        }
    }
    fn accepts(&self, approval: &Approval, device: &Value, now: Instant) -> bool {
        now.checked_duration_since(self.issued)
            .is_some_and(|d| d < Duration::from_secs(30))
            && self.confirmation.to_string() == approval.confirmation
            && self.selection == approval.selection
            && self.identity == fingerprint(device)
    }
}

#[cfg(feature = "wireless-receiver-lab")]
impl Session {
    // Sources, paths, deadlines and amplitude may NEVER be taken from an arbitrary client DTO.
    pub(crate) fn receiver_request(
        &mut self,
        app: &App,
        action: &str,
        body: Value,
    ) -> Result<Value> {
        ensure!(
            !self.active() && !crate::isolation_pending(&app.root),
            config::conflict("当前已有会话或隔离未恢复。")
        );
        match action {
            "cancel" => {
                #[derive(serde::Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Cancel {
                    confirmation: String,
                }
                let cancel: Cancel = serde_json::from_value(body)?;
                if self
                    .receiver_pending
                    .as_ref()
                    .is_some_and(|p| p.confirmation.to_string() == cancel.confirmation)
                {
                    self.receiver_pending = None;
                }
                Ok(json!({"cancelled":true}))
            }
            "prepare" => {
                self.receiver_pending = None;
                let selection: Selection = serde_json::from_value(body)?;
                selection.validate()?;
                let d = hardware::scan_receiver(&selection.device_id)?;
                let grant = Pending::new(selection, &d, Instant::now());
                let reply = json!({"confirmation":grant.confirmation.to_string(),"expiresInSeconds":30,"maxSeconds":30,"maxLevel":26});
                self.receiver_pending = Some(grant);
                Ok(reply)
            }
            "start" => {
                let pending = self
                    .receiver_pending
                    .take()
                    .ok_or_else(|| config::conflict("请重新核对本次无线实验，旧确认不可复用。"))?;
                let approval: Approval = serde_json::from_value(body)?;
                approval.selection.validate()?;
                ensure!(
                    pending.confirmation.to_string() == approval.confirmation
                        && pending.selection == approval.selection,
                    config::conflict("本次设备或音源与确认不一致。")
                );
                ensure!(
                    embedded_engine_supports_validation()
                        && fs::read(engine()).is_ok_and(|bytes| bytes == ENGINE.1),
                    config::conflict("没有与本实验版匹配的内嵌无线引擎，已拒绝启动。")
                );
                let sel = approval.selection.device_id.as_str();
                let d = hardware::scan_receiver(sel)?;
                ensure!(
                    pending.accepts(&approval, &d, Instant::now()),
                    config::conflict("无线实验确认已过期或设备已重新连接。")
                );
                hardware::ensure_device_idle(sel)?;
                hardware::forget_buttons(sel);
                hardware::forget_mapped_input(sel);
                let scope = approval.selection.audio_source_scope.as_str();
                let profile = validation_profile(&d, scope);
                let request = json!({"mode":"audio","deviceId":sel,"audioSourceScope":scope,"audioProcessId":approval.selection.audio_process_id});
                self.start_inner(app, &request, d, profile, StartKind::ReceiverValidation)?;
                Ok(self.status())
            }
            _ => Err(config::invalid("未知无线验证操作。")),
        }
    }
}

#[cfg(feature = "wireless-receiver-lab")]
pub(crate) fn embedded_engine_supports_validation() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        let marker = b"FLYDIGI_RECEIVER_VALIDATION_READY";
        ENGINE.1.windows(marker.len()).any(|s| s == marker)
    })
}

#[cfg(feature = "wireless-receiver-lab")]
fn validation_profile(d: &Value, scope: &str) -> Value {
    let mut p = config::defaults(d)["profile"].clone();
    p["sourceMode"] = json!("custom");
    p["flydigiInputSource"] = json!(scope);
    p["audioSourceExplicit"] = json!(scope == "system");
    p
}

#[cfg(feature = "wireless-receiver-lab")]
pub(super) fn worker_args(
    name: &str,
    host: &str,
    d: &Value,
    lease: &str,
    token: u64,
    birth: u64,
) -> Vec<String> {
    [
        "--flydigi-receiver-grip-v1",
        name,
        host,
        field(d, "pid"),
        field(d, "path"),
        field(d, "mappedPath"),
        field(d, "containerId"),
        lease,
        &format!("{token:016x}"),
        &birth.to_string(),
        "--confirm-wireless-continuous-validation",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

#[cfg(all(
    feature = "wireless-receiver-process",
    not(feature = "wireless-receiver-lab")
))]
mod process;
#[cfg(all(
    feature = "wireless-receiver-process",
    not(feature = "wireless-receiver-lab")
))]
pub(crate) use process::{
    ProcessGrant, ProcessPrepare, embedded_engine_supports_process, process_profile_guard,
    process_worker_args,
};

#[cfg(all(test, feature = "wireless-receiver-lab"))]
mod tests {
    use super::*;
    fn sel() -> Selection {
        Selection {
            device_id: "A".repeat(64),
            audio_source_scope: "process".into(),
            audio_process_id: Some("123:456".into()),
        }
    }
    #[test]
    fn receiver_validation_consent_expires_binds_source_paths_and_connection_generation() {
        let now = Instant::now();
        let d = json!({"id":"A".repeat(64),"containerId":"B".repeat(32),"path":"vendor#1","mappedPath":"mapped#1","receiverArrival":[100,200]});
        let p = Pending::new(sel(), &d, now);
        let mut a = Approval {
            selection: sel(),
            confirmation: p.confirmation.to_string(),
        };
        assert!(p.accepts(&a, &d, now));
        assert!(!p.accepts(&a, &d, now + Duration::from_secs(30)));
        for key in ["id", "containerId", "path", "mappedPath", "receiverArrival"] {
            let mut changed = d.clone();
            changed[key] = json!("changed");
            assert!(!p.accepts(&a, &changed, now));
        }
        a.selection.audio_process_id = Some("123:457".into());
        assert!(!p.accepts(&a, &d, now));
        a.selection = sel();
        a.confirmation = Uuid::new_v4().to_string();
        assert!(!p.accepts(&a, &d, now));
    }
    #[test]
    fn receiver_validation_cli_and_profile_are_grip_only_system_or_exact_process() -> Result<()> {
        let d = json!({"brand":"flydigi","provider":"flydigi","pid":"2501","path":"vendor","mappedPath":"mapped","containerId":"container","gripContinuous":true});
        for (scope, target, ok) in [
            ("system", None, true),
            ("process", Some("10:20"), true),
            ("system", Some("10:20"), false),
            ("process", None, false),
            ("process", Some("10:0"), false),
            ("apex-ring", None, false),
            ("telemetry", None, false),
            ("rear", None, false),
        ] {
            let mut s = sel();
            s.audio_source_scope = scope.into();
            s.audio_process_id = target.map(str::to_owned);
            assert_eq!(s.validate().is_ok(), ok);
            if !ok {
                continue;
            }
            let p = validation_profile(&d, scope);
            assert_eq!(p["grip"], true);
            assert_eq!(p["audioGrip"], true);
            assert_eq!(p["trigger"], false);
            assert_eq!(p["shoulder"], false);
            assert_ne!(p["adaptiveTriggers"], true);
            assert_ne!(p["adapterInput"], true);
            assert_eq!(p["audioResponse"], "continuous");
            config::validate(&p)?;
            let req = json!({"audioSourceScope":scope,"audioProcessId":target});
            assert_eq!(requested_audio_scope(&d, &p, &req)?, scope);
            let mut args = worker_args("name", "7", &d, "lease", 31, 987);
            args.extend(flydigi_source_args(&p, &req)?);
            assert_eq!(
                &args[..11],
                [
                    "--flydigi-receiver-grip-v1",
                    "name",
                    "7",
                    "2501",
                    "vendor",
                    "mapped",
                    "container",
                    "lease",
                    "000000000000001f",
                    "987",
                    "--confirm-wireless-continuous-validation"
                ]
            );
            assert_eq!(args[11], scope);
            assert_eq!(args.get(12).map(String::as_str), target);
        }
        assert!(
            serde_json::from_value::<Selection>(
                json!({"deviceId":"A".repeat(64),"audioSourceScope":"system","path":"forged"})
            )
            .is_err()
        );
        Ok(())
    }
}
