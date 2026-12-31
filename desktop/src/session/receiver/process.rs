// SPDX-License-Identifier: GPL-3.0-only
//! Opt-in daily candidate. Reuse the lab's one-use identity-bound grant,
//! but never accept a lab grant, duration, PCM scope or worker entry here.
use super::*;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ProcessPrepare {
    pub(crate) device_id: String,
    pub(crate) audio_process_id: String,
    pub(crate) binding_revision: String,
}
impl ProcessPrepare {
    fn selection(&self) -> Selection {
        Selection {
            device_id: self.device_id.clone(),
            audio_source_scope: "process".into(),
            audio_process_id: Some(self.audio_process_id.clone()),
        }
    }
    pub(crate) fn validate(&self) -> Result<()> {
        self.selection().validate()?;
        ensure!(
            self.binding_revision.len() == 64
                && self.binding_revision.bytes().all(|b| b.is_ascii_hexdigit()),
            config::invalid("无线设备连接代次无效。")
        );
        Ok(())
    }
}

pub(crate) struct ProcessGrant {
    pending: Pending,
    tag: String,
    revision: String,
}
impl ProcessGrant {
    fn check(&self, request: &Value, d: &Value, tag: &str, now: Instant) -> bool {
        let approval = Approval {
            selection: Selection {
                device_id: field(request, "deviceId").into(),
                audio_source_scope: field(request, "audioSourceScope").into(),
                audio_process_id: request["audioProcessId"].as_str().map(str::to_owned),
            },
            confirmation: field(request, "receiverConfirmation").into(),
        };
        self.pending.accepts(&approval, d, now)
            && self.tag == tag
            && self.revision == d["receiverProcessGrip"]["bindingRevision"]
            && self.revision == request["receiverBindingRevision"]
    }
}
impl Session {
    pub(crate) fn issue_receiver_process_grant(
        &mut self,
        request: ProcessPrepare,
        d: &Value,
        profile: &Value,
        tag: &str,
    ) -> Result<Value> {
        self.receiver_process_pending = None;
        ensure!(!self.active(), config::conflict("请先停止当前会话。"));
        request.validate()?;
        process_profile_guard(d, profile)?;
        ensure!(
            d["id"] == request.device_id
                && d["receiverProcessGrip"]["bindingRevision"] == request.binding_revision,
            config::conflict("手柄连接已改变，请刷新设备后重新启动。")
        );
        let pending = Pending::new(request.selection(), d, Instant::now());
        let reply = json!({"confirmation":pending.confirmation.to_string(),"expiresInSeconds":30,"maxSeconds":900,"maxLevel":26});
        self.receiver_process_pending = Some(ProcessGrant {
            pending,
            tag: tag.into(),
            revision: request.binding_revision,
        });
        Ok(reply)
    }
    pub(crate) fn drop_receiver_process_grant(&mut self) {
        self.receiver_process_pending = None;
    }
    pub(crate) fn cancel_receiver_process_grant(&mut self, confirmation: &str) {
        if self
            .receiver_process_pending
            .as_ref()
            .is_some_and(|p| p.pending.confirmation.to_string() == confirmation)
        {
            self.receiver_process_pending = None;
        }
    }
    pub(crate) fn take_receiver_process_grant(&mut self) -> Result<ProcessGrant> {
        self.receiver_process_pending
            .take()
            .ok_or_else(|| config::conflict("请重新确认本次无线启动，旧授权不可复用。"))
    }
    pub(crate) fn start_receiver_process(
        &mut self,
        app: &App,
        request: &Value,
        d: Value,
        p: Value,
        tag: &str,
        grant: ProcessGrant,
    ) -> Result<()> {
        ensure!(
            request["mode"] == "audio"
                && request["pid"] == "2501"
                && request["outputRoute"] == "receiverProcessV1"
                && grant.check(request, &d, tag, Instant::now()),
            config::conflict("无线启动授权已过期或设备、进程、配置已变化，请重新确认。")
        );
        process_profile_guard(&d, &p)?;
        ensure!(
            embedded_engine_supports_process()
                && fs::read(engine()).is_ok_and(|bytes| bytes == ENGINE.1),
            config::conflict("没有与本候选匹配的内嵌无线进程引擎。")
        );
        self.start_inner(app, request, d, p, StartKind::ReceiverProcess)
    }
}

pub(crate) fn embedded_engine_supports_process() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        let marker = b"FLYDIGI_RECEIVER_PROCESS_RUNTIME_BUILD_V1";
        let lab = b"FLYDIGI_RECEIVER_VALIDATION_READY";
        ENGINE.1.windows(marker.len()).any(|b| b == marker)
            && !ENGINE.1.windows(lab.len()).any(|b| b == lab)
    })
}
pub(crate) fn process_profile_guard(d: &Value, p: &Value) -> Result<()> {
    let g = &d["receiverProcessGrip"];
    ensure!(
        d["brand"] == "flydigi"
            && d["provider"] == "flydigi"
            && d["pid"] == "2501"
            && d["transport"] == "receiver"
            && d["receiverGrip"]["identityCandidate"] == true
            && d["directGripCandidate"] == false
            && d["gripContinuous"] == true
            && g["version"] == 1
            && g["route"] == "receiverProcessV1"
            && g["candidate"] == true
            && g["source"] == "process"
            && g["transport"] == "receiver"
            && g["requiresFreshGesture"] == true
            && g["sampleEvidence"] == "rc24-30s-process-left-right-stop"
            && g["bindingRevision"]
                .as_str()
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            && d["modelIdentityUncertain"] != true
            && g["maxLevel"] == 26
            && g["maxSeconds"] == 900
            && g["dailyVerified"] == false,
        config::invalid("未确认唯一无线接收器日用候选，禁止输出。")
    );
    config::validate(p)?;
    ensure!(
        matches!(config::source_mode(p), "custom" | "deep")
            && p["audioResponse"] == "continuous"
            && p["flydigiInputSource"] == "process"
            && p["audioSourceExplicit"] != true
            && p["grip"] == true
            && p["audioGrip"] == true
            && p["shoulder"] == false
            && p["trigger"] == false
            && [
                "shoulderPress",
                "triggerPress",
                "adaptiveTriggers",
                "adaptiveResistance",
                "adapterInput"
            ]
            .iter()
            .all(|key| p[*key] != true),
        config::invalid(
            "无线双握把候选仅支持明确指定进程；请启用双握把连续音频，关闭其他通道及外部来源。"
        )
    );
    Ok(())
}
pub(crate) fn process_worker_args(
    name: &str,
    host: &str,
    d: &Value,
    lease: &str,
    token: u64,
    birth: u64,
    process: &str,
) -> Vec<String> {
    [
        "--flydigi-receiver-process-grip-v1",
        name,
        host,
        field(d, "pid"),
        field(d, "path"),
        field(d, "mappedPath"),
        field(d, "containerId"),
        lease,
        &format!("{token:016x}"),
        &birth.to_string(),
        "--confirm-wireless-process-session-v1",
        process,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn candidate() -> Value {
        json!({"brand":"flydigi","provider":"flydigi","pid":"2501","transport":"receiver","id":"A".repeat(64),"containerId":"B".repeat(32),
          "path":"vendor","mappedPath":"mapped","receiverArrival":[1,2],"receiverGrip":{"identityCandidate":true},"directGripCandidate":false,"gripContinuous":true,
          "receiverProcessGrip":{"version":1,"route":"receiverProcessV1","candidate":true,"source":"process","transport":"receiver","requiresFreshGesture":true,
          "sampleEvidence":"rc24-30s-process-left-right-stop","bindingRevision":"C".repeat(64),"maxLevel":26,"maxSeconds":900,"dailyVerified":false}})
    }
    fn prepare() -> ProcessPrepare {
        ProcessPrepare {
            device_id: "A".repeat(64),
            audio_process_id: "12:34".into(),
            binding_revision: "C".repeat(64),
        }
    }
    #[test]
    fn receiver_daily_grant_is_one_use_and_binds_profile_process_arrival() -> Result<()> {
        let d = candidate();
        let p = config::defaults(&d)["profile"].clone();
        let mut s = Session::default();
        let g = s.issue_receiver_process_grant(prepare(), &d, &p, "etag")?;
        let body = json!({"deviceId":d["id"],"audioSourceScope":"process","audioProcessId":"12:34","receiverBindingRevision":"C".repeat(64),"receiverConfirmation":g["confirmation"]});
        let grant = s.take_receiver_process_grant()?;
        assert!(s.take_receiver_process_grant().is_err());
        assert!(grant.check(&body, &d, "etag", Instant::now()));
        assert!(!grant.check(&body, &d, "new-tag", Instant::now()));
        assert!(!grant.check(&body, &d, "etag", Instant::now() + Duration::from_secs(30)));
        for key in ["path", "mappedPath", "containerId", "receiverArrival"] {
            let mut bad = d.clone();
            bad[key] = json!("changed");
            assert!(!grant.check(&body, &bad, "etag", Instant::now()));
        }
        for key in [
            "deviceId",
            "audioProcessId",
            "audioSourceScope",
            "receiverConfirmation",
            "receiverBindingRevision",
        ] {
            let mut bad = body.clone();
            bad[key] = json!("changed");
            assert!(!grant.check(&bad, &d, "etag", Instant::now()));
        }
        let g = s.issue_receiver_process_grant(prepare(), &d, &p, "etag")?;
        s.cancel_receiver_process_grant("unrelated");
        assert!(s.receiver_process_pending.is_some());
        s.cancel_receiver_process_grant(field(&g, "confirmation"));
        assert!(s.take_receiver_process_grant().is_err());
        Ok(())
    }
    #[test]
    fn receiver_daily_profile_and_cli_reject_other_modes_and_keep_cap() -> Result<()> {
        let d = candidate();
        let p = config::defaults(&d)["profile"].clone();
        process_profile_guard(&d, &p)?;
        assert!(
            config::start_guard(&d, &p).is_err(),
            "ordinary wired guard must not authorize the daily receiver"
        );
        for (key, val) in [
            ("flydigiInputSource", json!("system")),
            ("flydigiInputSource", json!("rear")),
            ("sourceMode", json!("pure")),
            ("sourceMode", json!("full")),
            ("trigger", json!(true)),
            ("grip", json!(false)),
            ("adapterInput", json!(true)),
        ] {
            let mut bad = p.clone();
            bad[key] = val;
            assert!(process_profile_guard(&d, &bad).is_err(), "{key}");
        }
        assert_eq!(
            process_worker_args("name", "9", &d, "lease", 0x12, 34, "56:78"),
            [
                "--flydigi-receiver-process-grip-v1",
                "name",
                "9",
                "2501",
                "vendor",
                "mapped",
                &"B".repeat(32),
                "lease",
                "0000000000000012",
                "34",
                "--confirm-wireless-process-session-v1",
                "56:78"
            ]
        );
        Ok(())
    }
}
