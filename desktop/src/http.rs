// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use axum::{
    Json,
    body::to_bytes,
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::json;
use session::field;
use std::{collections::HashMap, sync::atomic::Ordering};
use subtle::ConstantTimeEq;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
struct StartRequest {
    #[serde(default)]
    pid: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    device_id: Option<String>,
    #[serde(default)]
    audio_process_id: Option<String>,
    #[serde(default)]
    audio_source_scope: Option<String>,
    #[serde(default)]
    audio_endpoint_id: Option<String>,
    #[serde(default)]
    ds_game_process_id: Option<String>,
    #[serde(default)]
    rear_endpoint_id: Option<String>,
    #[serde(default)]
    rear_channel_mask: Option<u32>,
    #[serde(default)]
    apex_mapping_name: Option<String>,
    #[serde(default)]
    apex_producer_identity: Option<String>,
    #[serde(default)]
    telemetry_format: Option<String>,
    #[serde(default)]
    telemetry_port: Option<u16>,
    #[serde(default)]
    telemetry_sender_port: Option<u16>,
    #[serde(default)]
    isolate_physical: bool,
    #[serde(default)]
    output_route: Option<OutputRoute>,
    #[serde(default)]
    receiver_confirmation: Option<String>,
    #[serde(default)]
    receiver_binding_revision: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize)]
enum OutputRoute {
    #[serde(rename = "receiverProcessV1")]
    ReceiverProcess,
}
fn daily_route_enabled() -> bool {
    cfg!(all(
        feature = "wireless-receiver-process",
        not(feature = "wireless-receiver-lab")
    ))
}
fn valid_daily_request(request: &StartRequest) -> bool {
    if request.output_route.is_none() {
        return request.receiver_confirmation.is_none()
            && request.receiver_binding_revision.is_none();
    }
    daily_route_enabled()
        && request.mode.as_deref() == Some("audio")
        && request.pid.as_deref() == Some("2501")
        && request.audio_source_scope.as_deref() == Some("process")
        && request
            .audio_process_id
            .as_deref()
            .is_some_and(|v| session::parse_game_identity(v).is_some())
        && request
            .receiver_binding_revision
            .as_deref()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        && request
            .receiver_confirmation
            .as_deref()
            .is_some_and(|s| Uuid::parse_str(s).is_ok_and(|v| !v.is_nil()))
        && request.rear_endpoint_id.is_none()
        && request.rear_channel_mask.is_none()
        && request.audio_endpoint_id.is_none()
        && request.apex_mapping_name.is_none()
        && request.apex_producer_identity.is_none()
        && request.telemetry_format.is_none()
        && request.telemetry_port.is_none()
        && request.telemetry_sender_port.is_none()
        && request.ds_game_process_id.is_none()
        && !request.isolate_physical
}

/// The audited child must already have exited successfully. Its fixed
/// attach=false driverless loopback then emits these four complete stdout
/// lines in this order, with cleanup last. Do not accept old substrings,
/// duplicate/conflicting markers, or a partial oracle as Web success.
fn valid_flydigi_ds_software_report(report: &str) -> bool {
    let lines: Vec<_> = report.lines().filter(|line| !line.is_empty()).collect();
    let [neutral, integrated, stages, cleanup] = lines.as_slice() else {
        return false;
    };
    let count_at_least_three = |line: &str, prefix: &str, suffix: &str| {
        line.strip_prefix(prefix)
            .and_then(|value| value.strip_suffix(suffix))
            .is_some_and(|value| {
                !value.is_empty()
                    && value.bytes().all(|byte| byte.is_ascii_digit())
                    && value.parse::<u32>().is_ok_and(|count| count >= 3)
            })
    };
    count_at_least_three(
        neutral,
        "FLYDIGI_DS_NEUTRAL_BARRIER disarmed_confirmations=",
        " require_ack_before_arm=true hardware_output=false",
    ) && *integrated
        == "FLYDIGI_DS_INTEGRATED_PREVIEW input_owner=true rear_zero=true stereo=true complex_force_rejected=true lightbar_rgb_black_release=true stale_feedback_revoked=true fresh_recovery=true terminal_no_rearm=true hardware_output=false"
        && count_at_least_three(
            stages,
            "FLYDIGI_MOCK_STAGE_CHECKS exact_asb=9 held_stale=true fresh_disconnect=true terminal_polls=",
            " native_feedback_roles=verified_fake zero_barriers=verified_fake raw_lifecycle=verified_fake typed_stale=verified_fake",
        )
        && *cleanup
            == "PASS: Flydigi mock-only DS software loopback (attach=false, no HID/XInput/device)"
}

fn error(code: u16, msg: &str) -> Response {
    (
        StatusCode::from_u16(code).unwrap(),
        Json(json!({"error":msg})),
    )
        .into_response()
}
fn missing() -> Response {
    error(404, "未找到该接口。")
}
fn header<'a>(headers: &'a HeaderMap, key: &str) -> &'a str {
    let mut it = headers.get_all(key).iter();
    let first = it.next();
    if it.next().is_some() {
        return "";
    }
    first.and_then(|v| v.to_str().ok()).unwrap_or_default()
}
fn check(h: &HeaderMap, path: &str, method: &str, port: u16, token: &str) -> u16 {
    let host = header(h, "host").to_ascii_lowercase();
    let origin = header(h, "origin");
    let allowed = ["localhost", "127.0.0.1"];
    if !allowed
        .iter()
        .any(|s| host == *s || host == format!("{s}:{port}"))
        || h.contains_key("origin")
            && !allowed
                .iter()
                .any(|s| origin == format!("http://{s}:{port}"))
    {
        return 403;
    }
    if !matches!(method, "GET" | "HEAD" | "OPTIONS")
        && (header(h, "x-bt-haptics-request") != "1"
            || !header(h, "content-type")
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json"))
    {
        return 403;
    }
    if (path.starts_with("/api/") || path == "/api")
        && path != "/api/health"
        && (token.is_empty()
            || !bool::from(
                token
                    .as_bytes()
                    .ct_eq(header(h, "x-bt-haptics-token").as_bytes()),
            ))
    {
        return 401;
    }
    200
}
pub async fn serve(State(app): State<Arc<App>>, req: Request) -> Response {
    let mut path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_owned();
    let method = req.method().as_str().to_owned();
    let code = check(req.headers(), &path, &method, app.opt.port, &app.secret);
    let nonce = Uuid::new_v4().simple().to_string();
    let mut result = if code != 200 {
        error(
            code,
            if code == 401 {
                "缺少或无效的本地访问令牌，请从托盘菜单重新打开配置页面。"
            } else {
                "请求来源不受支持"
            },
        )
    } else if path == "/api/health" && matches!(method.as_str(), "GET" | "HEAD") {
        Json(json!({"ok":true})).into_response()
    } else if path.starts_with("/api/") {
        let tag = header(req.headers(), "if-match").to_owned();
        let import = path.trim_end_matches('/').ends_with("/presets/import");
        let limit = if import {
            2 * 1024 * 1024
        } else {
            6 * 1024 * 1024
        };
        let read =
            tokio::time::timeout(Duration::from_secs(10), to_bytes(req.into_body(), limit)).await;
        match read {
            Ok(Ok(data)) => {
                let parsed = if data.is_empty() && matches!(method.as_str(), "GET" | "HEAD") {
                    Some(Value::Null)
                } else if import {
                    config::decode_text(&data).and_then(|text| serde_json::from_str(&text).ok())
                } else {
                    serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data)).ok()
                };
                if let (Some(body), Ok(params)) = (parsed, serde_urlencoded::from_str(&query)) {
                    let method = if method == "HEAD" {
                        "GET".to_owned()
                    } else {
                        method
                    };
                    tokio::task::spawn_blocking(move || {
                        api(&app, &method, &path, &params, &tag, body)
                    })
                    .await
                    .unwrap_or_else(|_| Ok(error(500, "请求处理失败。")))
                    .unwrap_or_else(|e| {
                        if e.is::<serde_json::Error>() {
                            return error(400, "无法读取 JSON 配置。");
                        }
                        let code = config::error_status(&e)
                            .or_else(|| e.is::<NotConnected>().then_some(404))
                            .or_else(|| e.is::<std::io::Error>().then_some(503))
                            .unwrap_or(409);
                        error(code, &session::sanitize_error(&e.to_string()))
                    })
                } else {
                    error(400, "无法读取 JSON 配置或查询参数。")
                }
            }
            Ok(Err(_)) => error(400, "请求体过大或读取失败。"),
            Err(_) => error(408, "读取请求超时。"),
        }
    } else if matches!(method.as_str(), "GET" | "HEAD") {
        if path == "/release" {
            path.push('/')
        }
        let nonce = nonce.clone();
        tokio::task::spawn_blocking(move || resource(&app, &path, &nonce))
            .await
            .unwrap_or_else(|_| missing())
    } else {
        missing()
    };
    let inline = if result.headers().contains_key("x-lab") {
        result.headers_mut().remove("x-lab");
        format!(" 'nonce-{nonce}'")
    } else {
        String::new()
    };
    let policy = format!(
        "default-src 'none'; script-src 'self'{inline}; style-src 'self'{inline}; img-src 'self' blob:; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"
    );
    for (name, value) in [
        ("content-security-policy", policy.as_str()),
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("x-frame-options", "DENY"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        result.headers_mut().insert(name, value.parse().unwrap());
    }
    result
}
fn resource(app: &App, path: &str, nonce: &str) -> Response {
    let name = match path {
        "/" | "/release/" => {
            app.visits.fetch_add(1, Ordering::Relaxed);
            return axum::response::Html(
                include_str!("../../src/BT-Haptics.Web/wwwroot/index.html").replace(
                    "<html lang=\"zh-CN\">",
                    &format!("<html lang=\"zh-CN\" class=\"{}\">", app.opt.classes()),
                ),
            )
            .into_response();
        }
        "/bridge-lab/" if app.opt.loopback() => {
            app.visits.fetch_add(1, Ordering::Relaxed);
            return (
                [("x-lab", "1")],
                axum::response::Html(include_str!("lab.html").replace("{{nonce}}", nonce)),
            )
                .into_response();
        }
        name if matches!(name, "/favicon.ico" | "/app-icon.ico")
            || (name == "/favicon.svg" && !cfg!(feature = "local-art")) =>
        {
            return (
                [("content-type", "image/x-icon")],
                include_bytes!("../../src/BT-Haptics.Web/tray.ico").as_slice(),
            )
                .into_response();
        }
        "/apex5-local.png" => {
            return match &app.opt.local_apex5_art {
                Some(bytes) => ([("content-type", "image/png")], bytes.clone()).into_response(),
                None => missing(),
            };
        }
        "/ps5.png" => "ds5.png",
        "/game-levels.js" => "public-game-levels.js",
        name if name.starts_with("/pad/") => {
            let id = &name[5..];
            let (mime, bytes) = hardware::art(id.trim_end_matches(".svg"), !id.ends_with(".svg"));
            return if bytes.is_empty() {
                missing()
            } else {
                ([("content-type", mime)], bytes).into_response()
            };
        }
        other => other.trim_start_matches('/'),
    };
    let asset: Option<(&str, &'static [u8])> = include!(concat!(env!("OUT_DIR"), "/assets.rs"));
    match asset {
        Some((mime, bytes)) => ([("content-type", mime)], bytes).into_response(),
        None => missing(),
    }
}
fn etag(v: &Value) -> String {
    format!("\"{}\"", digest(v.to_string().as_bytes()))
}
fn versioned(v: Value) -> Response {
    let tag = etag(v.get("presets").unwrap_or(&v));
    ([("etag", tag)], Json(v)).into_response()
}
fn public(mut d: Value) -> Value {
    if let Some(m) = d.as_object_mut() {
        m.remove("path");
        m.remove("reportPath");
        m.remove("mappedPath");
        m.remove("receiverArrival");
    }
    d
}
fn motor_test_guard(profile: &Value) -> Result<()> {
    ensure!(
        config::source_mode(profile) != "pure",
        "纯净模式不发送测试震动；请在游戏内测试，或先切换到其他来源模式。"
    );
    Ok(())
}
fn managed_apex_name(name: &str) -> bool {
    name.to_ascii_lowercase()
        .starts_with(r"local\bthaptics-apex-")
}
#[test]
fn managed_apex_namespace_is_reserved_after_stop() {
    assert!(managed_apex_name(r"Local\BTHaptics-Apex-old-mix"));
    assert!(managed_apex_name(r"local\bthaptics-apex-OLD"));
    assert!(!managed_apex_name(r"Local\external-provider"));
}
fn session_start_guard(device: &Value, ds: bool, profile: &Value) -> Result<()> {
    if !ds {
        config::start_guard(device, profile)?;
    }
    Ok(())
}
impl Studio {
    pub(crate) fn scan(&mut self, app: &App, display: bool) -> Result<Value> {
        let mut result = if display {
            hardware::scan_display()?
        } else {
            hardware::scan()?
        };
        let mut devices = result["devices"]
            .take()
            .as_array()
            .cloned()
            .unwrap_or_default();
        if display {
            let (mut active, receiver_process) = {
                let session = app.session();
                (session.device(), session.receiver_process_active())
            };
            if !active.is_null() && receiver_process {
                // The exact session owner can hold the mapped IG/vendor
                // interfaces exclusively. Preserve its identified model for
                // display, not a fresh start grant; no second reader is opened.
                active["status"] = json!("无线双握把会话已占用；当前输出以会话状态为准。");
                active["receiverProcessAttached"] = json!(true);
                hardware::mark_session_attached(&mut active);
                if let Some(index) = devices.iter().position(|d| d["id"] == active["id"]) {
                    devices[index] = active;
                } else {
                    devices.push(active);
                }
            } else if !active.is_null() && !devices.iter().any(|d| d["id"] == active["id"]) {
                active["status"] = json!("当前会话使用中，设备可能暂时隐藏");
                hardware::mark_session_attached(&mut active);
                devices.push(active);
            }
            if !devices.is_empty() {
                result["issue"] = Value::Null
            }
        } else if let Some(issue) = result["issue"].as_str() {
            bail!("{issue}")
        }
        self.devices = devices;
        let ids: Vec<String> = self
            .devices
            .iter()
            .filter_map(|d| d["id"].as_str().map(str::to_owned))
            .collect();
        hardware::retain_mapped_input(&ids);
        hardware::observe(&self.devices);
        result["devices"] = Value::Array(self.devices.iter().cloned().map(public).collect());
        Ok(result)
    }
    fn device(&self, key: &str, id: Option<&str>) -> Result<Value> {
        ensure!(
            matches!(key.len(), 4 | 64) && key.bytes().all(|v| v.is_ascii_hexdigit()),
            config::invalid("无效的手柄标识。")
        );
        let mut found = self.devices.iter().filter(|d| {
            (field(d, "pid").eq_ignore_ascii_case(key) || d["id"] == key)
                && id.is_none_or(|s| d["id"] == s)
        });
        let d = found.next().context(NotConnected)?;
        ensure!(found.next().is_none(), "请从同型号手柄中选择一台。");
        Ok(d.clone())
    }
}
#[derive(Debug)]
struct NotConnected;
impl std::fmt::Display for NotConnected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("设备已断开或连接方式已改变，请重新检测。")
    }
}
fn uuid(v: &Value) -> Option<Uuid> {
    Uuid::parse_str(v.as_str()?).ok().filter(|v| !v.is_nil())
}

// A blocked button poll must still describe why it is blocked. Without the
// state/backoff fields the page mistakes it for "no report" and retries too
// fast. Keep the same shape as hardware::buttons so old clients still parse it.
fn button_poll_blocked(id: &str, state: &str, message: &str, retry_after_ms: u64) -> Value {
    json!({
        "deviceId": id,
        "state": state,
        "available": false,
        "mask": 0,
        "message": message,
        "buttons": null,
        "axes": null,
        "triggers": null,
        "extraButtons": null,
        "lastValidAt": null,
        "lastValidAgeMs": null,
        "retryAfterMs": retry_after_ms
    })
}

fn options(root: &Path) -> Result<Value> {
    let mut opts = config::read(root, &Value::Null, "options")?;
    opts["startAtLogin"] = json!(hardware::login());
    Ok(opts)
}
fn merge_options(value: Value, current: &Value) -> Result<Value> {
    let has = |key: &str| {
        value
            .as_object()
            .is_some_and(|obj| obj.keys().any(|k| k.eq_ignore_ascii_case(key)))
    };
    let has_keep_awake = has("keepAwake");
    let has_start_at_login = has("startAtLogin");
    let mut value = config::options(value)?;
    if !has_keep_awake {
        value["keepAwake"] = current["keepAwake"].clone();
    }
    if !has_start_at_login {
        value["startAtLogin"] = current["startAtLogin"].clone();
    }
    value["playbackGains"] = current["playbackGains"].clone();
    Ok(value)
}
fn save_options(app: &App, value: Value, current: Value) -> Result<Value> {
    let root = &app.root;
    // Full type validation and normalization happen before the startup entry
    // or any file can be modified.
    let value = merge_options(value, &current)?;
    let keep_awake = value["keepAwake"] == true;
    let enabled = value["startAtLogin"].as_bool().unwrap_or(false);
    let before = current["startAtLogin"] == true;
    if enabled != before {
        hardware::set_login(enabled)?
    }
    if let Err(e) = config::write(root, &Value::Null, "options", value) {
        if enabled != before {
            hardware::set_login(before).context("保存失败且无法恢复开机启动项。")?
        }
        return Err(e);
    }
    app.keep_awake.set(keep_awake);
    options(root)
}
type Query = HashMap<String, String>;
fn api(app: &App, method: &str, path: &str, q: &Query, tag: &str, body: Value) -> Result<Response> {
    let parts = path[5..]
        .trim_end_matches('/')
        .split('/')
        .collect::<Vec<_>>();
    let route = (method, parts.as_slice());
    let root = &app.root;
    let need = || error(428, "请先读取最新配置再修改。");
    let stale = || error(412, "配置已更新，请重新读取后再修改。");
    let invalid = || error(400, "无效的请求参数，请刷新页面后重试。");
    let mut start_request = None;
    if parts.first() == Some(&"audio") {
        ensure!(!app.closing.load(Ordering::Acquire), "程序正在退出。");
    }
    match route {
        (
            "POST",
            [
                "session",
                "receiver-process",
                action @ ("prepare" | "cancel"),
            ],
        ) => {
            #[cfg(not(all(
                feature = "wireless-receiver-process",
                not(feature = "wireless-receiver-lab")
            )))]
            {
                let _ = action;
                return Ok(missing());
            }
            #[cfg(all(
                feature = "wireless-receiver-process",
                not(feature = "wireless-receiver-lab")
            ))]
            {
                let _operation = app.begin_operation()?;
                if *action == "cancel" {
                    #[derive(serde::Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Cancel {
                        confirmation: String,
                    }
                    let cancel: Cancel = serde_json::from_value(body)?;
                    app.session
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .cancel_receiver_process_grant(&cancel.confirmation);
                    return Ok(Json(json!({"cancelled":true})).into_response());
                }
                ensure!(
                    !app.session().active() && !crate::isolation_pending(root),
                    config::conflict("当前已有会话或隔离未恢复。")
                );
                app.session
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .drop_receiver_process_grant();
                let request: session::receiver::ProcessPrepare = serde_json::from_value(body)?;
                request.validate()?;
                if tag.is_empty() {
                    return Ok(need());
                }
                let _probe = app.begin_probe()?;
                let _device_io = app.claim_device();
                ensure!(
                    session::receiver::embedded_engine_supports_process(),
                    config::conflict("缺少独立日用引擎，无法开始无线候选。")
                );
                let d = hardware::scan_receiver(&request.device_id)?;
                let profile = config::read(root, &d, "profile")?;
                if tag != etag(&profile) {
                    return Ok(stale());
                }
                return Ok(Json(
                    app.session
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .issue_receiver_process_grant(request, &d, &profile, tag)?,
                )
                .into_response());
            }
        }
        (
            "POST",
            [
                "session",
                "receiver-validation",
                action @ ("prepare" | "start" | "cancel"),
            ],
        ) => {
            #[cfg(not(feature = "wireless-receiver-lab"))]
            {
                let _ = action;
                return Ok(missing());
            }
            #[cfg(feature = "wireless-receiver-lab")]
            {
                let _operation = app.begin_operation()?;
                let _probe = app.begin_probe()?;
                let _io = app.claim_device();
                return Ok(Json(
                    app.session
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .receiver_request(app, action, body)?,
                )
                .into_response());
            }
        }
        ("GET", ["status"]) => {
            let (active, status, recovering) = {
                let session = app.session();
                (
                    session.device(),
                    session.status(),
                    isolation_recovery::status(root, &app.build, app.warning, session.active()),
                )
            };
            return Ok(Json(json!({"version":VERSION,"port":app.opt.port,"build":app.build,"profileDirectory":root,"logDirectory":root.join("logs"),
    "selectedDevicePid":field(&active,"pid"),"session":status,"activeDevice":public(active),
    "keepAwake":app.keep_awake.status(),"inputRates":hardware::rates(),"drivers":hardware::drivers(),"configurationWarning":config::warning(), "isolationRecovery":recovering})).into_response());
        }
        ("GET", ["session"]) => return Ok(Json(app.session().status()).into_response()),
        ("GET", ["session", "diagnostics"]) => {
            return Ok(Json(app.session().diagnostics()).into_response());
        }
        ("GET", ["session", "diagnostics", "export"]) => {
            let data = app.session().diagnostics();
            return Ok((
                [(
                    "content-disposition",
                    "attachment; filename=\"BT-Haptics-diagnostics.json\"",
                )],
                Json(data),
            )
                .into_response());
        }
        ("GET", ["drivers"]) => return Ok(Json(hardware::fresh_drivers()).into_response()),
        (
            "GET",
            [
                "audio",
                action @ ("default-playback" | "render-formats" | "processes" | "rear-endpoints"),
            ],
        ) => {
            let _audio_list = app.begin_audio_list()?;
            return Ok(Json(probe::list(action)?).into_response());
        }
        ("GET", ["games", "running"]) => {
            return Ok(Json(game_detection::snapshot(root)?).into_response());
        }
        ("GET", ["games", "process-icon", key]) => {
            use base64::Engine;
            let icon = game_detection::icon(root, key)?
                .map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes));
            return Ok(Json(json!({"ico":icon})).into_response());
        }
        ("GET", ["games", "flydigi-catalog"]) => {
            let rows = flydigi_catalog::load(&app.root).map_err(config::invalid)?;
            return Ok(
                Json(json!({"games":rows,"evidence":"catalog-metadata-only"})).into_response(),
            );
        }
        (
            "POST",
            [
                "games",
                "flydigi-catalog",
                action @ ("installed" | "import" | "clear"),
            ],
        ) => {
            let _operation = app.begin_operation()?;
            let rows = match *action {
                "installed" => flydigi_catalog::import_path(
                    &flydigi_catalog::known_local_catalog_path().map_err(config::invalid)?,
                )
                .map_err(config::invalid)?,
                "import" => flydigi_catalog::parse_catalog(
                    body["text"].as_str().context("请选择JSON文件")?.as_bytes(),
                )
                .map_err(config::invalid)?,
                "clear" => {
                    flydigi_catalog::clear(&app.root).map_err(config::invalid)?;
                    Vec::new()
                }
                _ => unreachable!(),
            };
            if *action != "clear" {
                flydigi_catalog::save(&app.root, &rows).map_err(config::invalid)?;
            }
            return Ok(
                Json(json!({"games":rows,"evidence":"catalog-metadata-only"})).into_response(),
            );
        }
        ("POST", ["test", "flydigi-ds-software"]) => {
            let _operation = app.begin_operation()?;
            let _probe = app.begin_probe()?;
            ensure!(
                !app.session().active(),
                config::conflict("请先停止运行中的触觉会话。")
            );
            let bridge = app
                .opt
                .bridge
                .as_ref()
                .context("此构建没有附带软件桥接。")?;
            ensure!(
                !PAD.1.is_empty()
                    && !ENGINE.1.is_empty()
                    && fs::read(bridge).is_ok_and(|b| b == PAD.1)
                    && fs::read(engine()).is_ok_and(|b| b == ENGINE.1),
                config::conflict("软件自检只使用本项目内嵌且校验一致的桥接。")
            );
            let dll = bridge.with_file_name("libVIIPER.dll");
            let report = probe::execute(
                bridge,
                &[
                    "--flydigi-ds-mock-loopback",
                    &dll.to_string_lossy(),
                    &engine().to_string_lossy(),
                    "--confirm-driverless-software-loopback",
                ],
                vec![],
                12,
            )?;
            ensure!(
                valid_flydigi_ds_software_report(&report),
                "驱动无关软件自检没有通过。"
            );
            return Ok(Json(json!({"softwareValidated":true,"exactInputStages":9,"feedbackRoles":true,"zeroBarriers":true,"realHardwareValidated":false,"deviceTouched":false,"virtualDeviceAttached":false})).into_response());
        }
        ("GET", ["apex-provider", "status"]) => {
            let mut provider = app.provider.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(p) = provider.as_mut() {
                let _ = p.terminal();
            }
            return Ok(Json(
                provider
                    .as_ref()
                    .map_or(json!({"stage":"idle"}), |p| p.status()),
            )
            .into_response());
        }
        (
            "POST",
            [
                "apex-provider",
                action @ ("prepare" | "approve" | "select" | "stop"),
            ],
        ) => {
            let _operation = app.begin_operation()?;
            let mut provider = app.provider.lock().unwrap_or_else(|e| e.into_inner());
            if *action == "prepare" {
                ensure!(
                    !app.session().active(),
                    config::conflict("请先结束当前触觉会话。")
                );
                ensure!(
                    provider.as_mut().is_none_or(|p| p.terminal()),
                    config::conflict("请先停止当前分轨宿主。")
                );
                let device_id = field(&body, "deviceId");
                let game = field(&body, "gameProcessId");
                ensure!(
                    app.lock().devices.iter().any(|d| d["id"] == device_id
                        && (d["brand"] == "flydigi" && d["directGripCandidate"] == true
                            || d["brand"] != "flydigi"
                                && d["direct"] == true
                                && d["input"] == true
                                && d["nativeRhythm"] == true)),
                    config::invalid("请选择可启动的北通原生音频设备或飞智有线握把候选。")
                );
                *provider = Some(apex_provider::ProviderHost::start(device_id, game)?);
            } else {
                let p = provider.as_mut().context("没有分轨宿主")?;
                let id = field(&body, "sessionId");
                ensure!(
                    p.status()["sessionId"] == id,
                    config::conflict("分轨宿主会话已变更。")
                );
                match *action {
                    "approve" => p.approve(id, field(&body, "identity"))?,
                    "select" => p.select(
                        id,
                        field(&body, "mode"),
                        serde_json::from_value(body["groupIds"].clone())?,
                        &body["groupGains"],
                    )?,
                    "stop" => {
                        p.stop();
                    }
                    _ => unreachable!(),
                }
            }
            return Ok(Json(
                provider
                    .as_ref()
                    .map_or(json!({"stage":"idle"}), |p| p.status()),
            )
            .into_response());
        }
        ("POST", ["session", "start"]) => {
            let Ok(request) = serde_json::from_value::<StartRequest>(body.clone()) else {
                return Ok(invalid());
            };
            let mode = request.mode.as_deref().unwrap_or_default();
            if !valid_daily_request(&request)
                || !matches!(mode, "audio" | "dualsense")
                || (request.isolate_physical && mode != "dualsense")
                || (mode != "audio"
                    && (request.audio_process_id.is_some()
                        || request.audio_endpoint_id.is_some()
                        || request.rear_endpoint_id.is_some()
                        || request.rear_channel_mask.is_some()))
                || (request.rear_endpoint_id.is_some() != request.rear_channel_mask.is_some())
                || (request.apex_mapping_name.is_some() != request.apex_producer_identity.is_some())
                || (request.telemetry_format.is_some() != request.telemetry_port.is_some())
                || (request.telemetry_format.is_some() != request.telemetry_sender_port.is_some())
                || (mode != "audio" && request.telemetry_format.is_some())
                || (mode != "audio" && request.apex_mapping_name.is_some())
                || (request.ds_game_process_id.is_some() && mode != "dualsense")
                || request
                    .ds_game_process_id
                    .as_deref()
                    .is_some_and(|id| session::parse_game_identity(id).is_none())
                || (mode == "dualsense" && !app.opt.native)
                || request.pid.as_deref().unwrap_or_default().trim().is_empty()
                || request
                    .device_id
                    .as_deref()
                    .unwrap_or_default()
                    .trim()
                    .is_empty()
            {
                return Ok(invalid());
            }
            if tag.is_empty() {
                return Ok(need());
            }
            start_request = Some(request);
        }
        ("PUT", ["options"]) => {
            if config::validate_options(&body).is_err() {
                return Ok(invalid());
            }
            if tag.is_empty() {
                return Ok(need());
            }
        }
        ("POST", ["test", "motor"]) => {
            let valid = !field(&body, "pid").trim().is_empty()
                && !field(&body, "deviceId").trim().is_empty()
                && body["channel"]
                    .as_i64()
                    .is_some_and(|c| (0..=5).contains(&c));
            if !valid {
                return Ok(invalid());
            }
        }
        ("POST", ["devices", _, "grip-compatible"]) => {
            let valid = body.is_object()
                && match body.get("sessionId") {
                    None | Some(Value::Null) => true,
                    Some(Value::String(s)) => Uuid::parse_str(s).is_ok_and(|u| !u.is_nil()),
                    _ => false,
                };
            if !valid {
                return Ok(invalid());
            }
            if tag.is_empty() {
                return Ok(need());
            }
        }
        ("PUT", ["devices", _, "profile" | "dualsense" | "presets"])
        | ("POST", ["devices", _, "presets", "import"])
            if tag.is_empty() =>
        {
            return Ok(need());
        }
        _ => (),
    }
    let _operation = if method != "GET" && parts.first() != Some(&"audio") {
        Some(app.begin_operation()?)
    } else {
        None
    };
    ensure!(!app.closing.load(Ordering::Acquire), "程序正在退出。");
    if method == "PUT"
        && q.get("sessionId")
            .is_some_and(|s| !Uuid::parse_str(s).is_ok_and(|u| !u.is_nil()))
    {
        return Ok(invalid());
    }
    let device = |key: &str, id: Option<&str>| app.lock().device(key, id);
    let id = q.get("deviceId").map(String::as_str);
    let result = match route {
        ("GET", ["devices"]) => {
            let scan = app.lock().scan(app, true)?;
            if q.get("activity").is_some_and(|s| s == "1") {
                let ids: Vec<String> = scan["devices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|device| device["id"].as_str().map(str::to_owned))
                    .collect();
                hardware::note_activity(&ids);
            }
            if q.get("details").is_some_and(|s| s == "true") {
                scan
            } else {
                scan["devices"].clone()
            }
        }
        ("GET", ["options"]) => return Ok(versioned(options(root)?)),
        ("PUT", ["options"]) => {
            let current = options(root)?;
            if tag != etag(&current) {
                return Ok(stale());
            }
            return Ok(versioned(save_options(app, body, current)?));
        }
        ("GET", ["devices", key, "serial"]) => {
            json!({"serial":hardware::serial(&device(key,None)?)?})
        }
        ("GET", ["devices", key, "defaults"]) => config::defaults(&device(key, None)?),
        ("GET", ["devices", key, "backup", mode]) => {
            config::backup(root, &device(key, None)?, mode)?
        }
        ("GET", ["devices", key, "presets", "export"]) => {
            let d = device(key, None)?;
            let pack = json!({"version":1,"model":d["name"],"modelCode":d["modelCode"],"productId":d["pid"],"presets":config::read(root,&d,"presets")?});
            let file = format!(
                "attachment; filename=\"{}-{}-presets.json\"",
                field(&d, "modelCode"),
                field(&d, "pid")
            );
            return Ok(([("content-disposition", file)], Json(pack)).into_response());
        }
        ("POST", ["devices", key, "presets", "import"]) => {
            let d = device(key, None)?;
            if tag != etag(&config::read(root, &d, "presets")?) {
                return Ok(stale());
            }
            return Ok(versioned(config::import(root, &d, body)?));
        }
        ("POST", ["devices", key, "grip-compatible"]) => {
            let d = device(key, id)?;
            let current = config::read(root, &d, "profile")?;
            if tag != etag(&current) {
                return Ok(stale());
            }
            let next = config::grip_compatible(&d, &current)?;
            if etag(&next) == etag(&current) {
                return Ok(versioned(current));
            }
            ensure!(
                hardware::can_grip(&d, &next),
                "仅双握把兼容模式需要唯一在线的匹配 XInput 手柄，请检查连接或断开同型号的其他手柄。"
            );
            let expected = match body.get("sessionId") {
                Some(Value::String(s)) => Uuid::parse_str(s).ok(),
                _ => None,
            };
            app.session().prepare_grip_switch(&d, expected)?;
            return Ok(versioned(config::write_grip_compatible(
                root, &d, &current, next,
            )?));
        }
        ("GET" | "PUT", ["devices", key, kind @ ("profile" | "presets" | "dualsense")]) => {
            let d = device(key, id)?;
            let current = config::read(root, &d, kind)?;
            if method == "GET" {
                return Ok(versioned(current));
            }
            if tag != etag(&current) {
                return Ok(stale());
            }
            let saved = if *kind == "presets" {
                config::write(root, &d, kind, body)?
            } else {
                app.session()
                    .save(root, &d, kind, body, q.get("deviceId"), q.get("sessionId"))?
            };
            return Ok(versioned(saved));
        }
        ("POST", ["session", "bridge-loopback"]) if app.opt.loopback() => {
            app.session
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .start(app, &body, Value::Null, Value::Null)?;
            app.session().status()
        }
        ("POST", ["session", "start"]) => {
            ensure!(!app.session().active(), "请先停止当前会话。");
            ensure!(
                !crate::isolation_pending(root),
                "{}",
                crate::ISOLATION_RECOVERY_BLOCKED
            );
            let _probe = app.begin_probe()?;
            let request = start_request.context("启动请求未校验。")?;
            #[cfg(all(
                feature = "wireless-receiver-process",
                not(feature = "wireless-receiver-lab")
            ))]
            let daily_grant = if request.output_route == Some(OutputRoute::ReceiverProcess) {
                Some(
                    app.session
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .take_receiver_process_grant()?,
                )
            } else {
                app.session
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .drop_receiver_process_grant();
                None
            };
            ensure!(!hardware::vendor_running(), "请先从托盘退出北通智控。");
            let _device_io = app.claim_device();
            hardware::ensure_device_idle(request.device_id.as_deref().unwrap_or_default())?;
            hardware::forget_buttons(request.device_id.as_deref().unwrap_or_default());
            hardware::forget_mapped_input(request.device_id.as_deref().unwrap_or_default());
            let mut studio = app.lock();
            studio.scan(app, false)?;
            let pid = request.pid.as_deref().unwrap_or_default();
            let device_id = request.device_id.as_deref().unwrap_or_default();
            let d = studio.device(pid, Some(device_id))?;
            let ds = request.mode.as_deref() == Some("dualsense");
            if ds {
                ensure!(
                    studio
                        .devices
                        .iter()
                        .filter(|x| x["pid"] == d["pid"])
                        .count()
                        == 1,
                    "同型号请只连接一只，再刷新。"
                );
                let isolate = app.opt.isolated || request.isolate_physical;
                if let Some(message) = session::ds_device_error(&d, isolate) {
                    bail!("{message}");
                }
            }
            drop(studio);
            if ds {
                let drivers =
                    hardware::preview_drivers(app.opt.isolated || request.isolate_physical);
                ensure!(
                    drivers["previewReady"] == true,
                    "{}",
                    field(&drivers, "message")
                );
            }
            let profile = config::read(root, &d, if ds { "dualsense" } else { "profile" })?;
            if tag != etag(&profile) {
                return Ok(stale());
            }
            #[cfg(all(
                feature = "wireless-receiver-process",
                not(feature = "wireless-receiver-lab")
            ))]
            if let Some(grant) = daily_grant {
                app.session
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .start_receiver_process(app, &body, d, profile, tag, grant)?;
                return Ok(Json(app.session().status()).into_response());
            }
            session_start_guard(&d, ds, &profile)?;
            if !ds {
                session::requested_audio_scope(&d, &profile, &body)?;
            } else if profile["audioVibration"] == true {
                ensure!(
                    profile["audioSourceExplicit"] == true
                        && request.audio_source_scope.as_deref() == Some("ds-system"),
                    config::invalid("请先明确授权 DualSense 全电脑附加音频，或关闭附加音频。")
                );
            }
            let managed = {
                let provider = app.provider.lock().unwrap_or_else(|e| e.into_inner());
                let snapshot = provider.as_ref().map(|p| p.status());
                if let Some(s) = snapshot.as_ref().filter(|s| {
                    s["mapping"].as_str() == request.apex_mapping_name.as_deref()
                        && request.apex_mapping_name.is_some()
                }) {
                    ensure!(
                        s["stage"] == "ready"
                            && s["deviceId"] == d["id"]
                            && s["identity"].as_str() == request.apex_producer_identity.as_deref(),
                        config::conflict("受管分轨宿主目标或设备不匹配。")
                    );
                    s["sessionId"].as_str().map(str::to_owned)
                } else {
                    ensure!(
                        !request
                            .apex_mapping_name
                            .as_deref()
                            .is_some_and(managed_apex_name),
                        config::conflict("受管分轨映射已失效或未授权；请重新选择当前提供端。")
                    );
                    None
                }
            };
            if let Some(mid) = managed.as_deref() {
                let mut provider = app.provider.lock().unwrap_or_else(|e| e.into_inner());
                provider.as_mut().context("分轨宿主已断开")?.bind(mid)?;
            }
            let body = json!({
                "pid": request.pid,
                "mode": request.mode,
                "deviceId": request.device_id,
                "audioProcessId": request.audio_process_id,
                "audioSourceScope": request.audio_source_scope,
                "audioEndpointId": request.audio_endpoint_id,
                "dsGameProcessId":request.ds_game_process_id,
                "rearEndpointId": request.rear_endpoint_id,
                "rearChannelMask": request.rear_channel_mask,
                "apexMappingName": request.apex_mapping_name,
                "apexProducerIdentity": request.apex_producer_identity,
                "telemetryFormat":request.telemetry_format,
                "telemetryPort":request.telemetry_port,
                "telemetrySenderPort":request.telemetry_sender_port,
                "managedProviderSessionId":managed,
                "isolatePhysical": request.isolate_physical,
            });
            let result = app
                .session
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .start(app, &body, d, profile);
            if result.is_err()
                && let Some(mid) = managed.as_deref()
            {
                apex_provider::stop_matching(&app.provider, mid);
            }
            result?;
            app.session().status()
        }
        ("POST", ["session", "stop"]) => {
            let Some(id) = uuid(&body["sessionId"]) else {
                return Ok(invalid());
            };
            app.session().stop(Some(id))?;
            app.session().status()
        }
        ("PUT", ["session", "playback-gain"]) => {
            let (Some(rev), Some(gain)) = (
                uuid(&body["playbackRevision"]),
                body["gain"].as_i64().and_then(|n| i32::try_from(n).ok()),
            ) else {
                return Ok(invalid());
            };
            if !(-24..=24).contains(&gain) {
                return Ok(invalid());
            }
            app.session().gain(root, rev, gain)?;
            app.session().status()
        }
        ("POST", ["test", "motor"]) => {
            ensure!(!app.session().active(), "请先停止当前会话。");
            ensure!(
                !crate::isolation_pending(root),
                "{}",
                crate::ISOLATION_RECOVERY_BLOCKED
            );
            let Some(channel @ 0..=5) = body["channel"].as_i64() else {
                return Ok(invalid());
            };
            let _device_io = app.claim_device();
            hardware::ensure_device_idle(field(&body, "deviceId"))?;
            let mut studio = app.lock();
            studio.scan(app, false)?;
            let d = studio.device(field(&body, "pid"), Some(field(&body, "deviceId")))?;
            drop(studio);
            motor_test_guard(&config::read(root, &d, "profile")?)?;
            hardware::motor(&d, channel as i32)?;
            json!({"ok":true,"message":"测试指令已完成，请以实际手感确认通道。"})
        }
        ("GET", ["test", action @ ("input" | "buttons"), pid]) => {
            let Some(id) = id else { return Ok(invalid()) };
            let d = device(pid, Some(id))?;
            if *action == "input" {
                if d["mappedPhysicalBindingVerified"] == true
                    && d["brand"] == "flydigi"
                    && d["provider"] == "flydigi"
                {
                    if d["sessionAttached"] == true || app.session().active() {
                        hardware::forget_mapped_input(id);
                        Value::Null
                    } else {
                        hardware::mapped_input_read(&d)?
                    }
                } else if d["sessionAttached"] == true
                    || app
                        .lock()
                        .devices
                        .iter()
                        .filter(|x| x["pid"] == d["pid"])
                        .count()
                        != 1
                {
                    Value::Null
                } else {
                    hardware::input(&d)?
                }
            } else if let Some(_poll) = app.poll_device() {
                if app.session().active() || hardware::vendor_running() {
                    // The cache may hold a sample from before the session or
                    // vendor tool took the device. Drop it so the next poll
                    // cannot surface it as fresh; an in-flight worker is
                    // allowed to finish and its result is simply discarded.
                    hardware::forget_buttons(id);
                    button_poll_blocked(id, "waiting", "请先停止会话并退出北通智控。", 1000)
                } else {
                    hardware::buttons(&d)?
                }
            } else {
                hardware::forget_buttons(id);
                button_poll_blocked(id, "busy", "正在进行其他设备操作。", 250)
            }
        }
        ("GET", ["devices", key, "report-rate"]) => {
            let Some(id) = id.filter(|s| !s.trim().is_empty()) else {
                return Ok(invalid());
            };
            let d = device(key, Some(id))?;
            if !hardware::report_rate_supported(&d) {
                json!({"supported":false,"rateHz":null,"message":"仅鲲鹏 70 6D 系列支持切换回报率。"})
            } else if let Some(_poll) = app.poll_device() {
                if app.session().active() || hardware::vendor_running() {
                    json!({"supported":true,"rateHz":null,"message":"请先停止会话并退出北通智控，再读取手柄回报率。"})
                } else {
                    hardware::report_rate(&d)?
                }
            } else {
                json!({"supported":true,"rateHz":null,"message":"正在进行其他设备操作，请稍后重试。"})
            }
        }
        ("PUT", ["devices", key, "report-rate"]) => {
            let Some(id) = id.filter(|s| !s.trim().is_empty()) else {
                return Ok(invalid());
            };
            let Some(rate) = body["rateHz"]
                .as_u64()
                .and_then(|value| u16::try_from(value).ok())
            else {
                return Ok(invalid());
            };
            if !matches!(rate, 500 | 1000) {
                return Ok(invalid());
            }
            ensure!(!app.session().active(), "请先停止当前会话。");
            ensure!(!hardware::vendor_running(), "请先从托盘退出北通智控。");
            ensure!(
                !crate::isolation_pending(root),
                "{}",
                crate::ISOLATION_RECOVERY_BLOCKED
            );
            let _device_io = app.claim_device();
            let mut studio = app.lock();
            studio.scan(app, false)?;
            let d = studio.device(key, Some(id))?;
            drop(studio);
            hardware::set_report_rate(&d, rate)?
        }
        ("POST", ["audio", action @ ("preview" | "replay")]) => {
            let _probe = app.begin_probe()?;
            ensure!(!app.session().active(), "请先停止当前会话。");
            probe::audio(action, &body)?
        }
        _ => return Ok(missing()),
    };
    Ok(Json(result).into_response())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flydigi_ds_software_report_demands_exact_integrated_neutral_and_final_cleanup() {
        // Literal actual driverless stdout, not composed by the parser.
        let neutral = "FLYDIGI_DS_NEUTRAL_BARRIER disarmed_confirmations=4 require_ack_before_arm=true hardware_output=false";
        let integrated = "FLYDIGI_DS_INTEGRATED_PREVIEW input_owner=true rear_zero=true stereo=true complex_force_rejected=true lightbar_rgb_black_release=true stale_feedback_revoked=true fresh_recovery=true terminal_no_rearm=true hardware_output=false";
        let stages = "FLYDIGI_MOCK_STAGE_CHECKS exact_asb=9 held_stale=true fresh_disconnect=true terminal_polls=3 native_feedback_roles=verified_fake zero_barriers=verified_fake raw_lifecycle=verified_fake typed_stale=verified_fake";
        let cleanup =
            "PASS: Flydigi mock-only DS software loopback (attach=false, no HID/XInput/device)";
        let pass = [neutral, integrated, stages, cleanup].join("\n");
        assert!(valid_flydigi_ds_software_report(&pass));
        assert!(valid_flydigi_ds_software_report(
            &pass.replace("\n", "\r\n")
        ));
        assert!(valid_flydigi_ds_software_report(&pass.replace(
            "disarmed_confirmations=4",
            "disarmed_confirmations=3"
        )));
        assert!(valid_flydigi_ds_software_report(
            &pass.replace("terminal_polls=3", "terminal_polls=5")
        ));

        for bad in [
            // The former substring gate would accept this single message.
            "exact_asb=9 native_feedback_roles=verified_fake zero_barriers=verified_fake raw_lifecycle=verified_fake PASS: Flydigi mock-only DS software loopback".to_string(),
            [integrated, stages, cleanup].join("\n"),
            [neutral, stages, cleanup].join("\n"),
            [neutral, integrated, cleanup].join("\n"),
            [neutral, integrated, stages].join("\n"),
            [neutral, integrated, integrated, stages, cleanup].join("\n"),
            [neutral, neutral, integrated, stages, cleanup].join("\n"),
            [neutral, integrated, stages, stages, cleanup].join("\n"),
            [neutral, integrated, stages, cleanup, cleanup].join("\n"),
            [neutral, integrated, cleanup, stages].join("\n"),
            pass.replace("exact_asb=9", "exact_asb=90"),
            pass.replace("terminal_polls=3", "terminal_polls=2"),
            pass.replace("terminal_polls=3", "terminal_polls=+3"),
            pass.replace("disarmed_confirmations=4", "disarmed_confirmations=2"),
            pass.replace("disarmed_confirmations=4", "disarmed_confirmations=42949672960"),
            pass.replace("require_ack_before_arm=true", "require_ack_before_arm=false"),
            pass.replace("hardware_output=false", "hardware_output=true"),
            pass.replace("terminal_no_rearm=true", "terminal_no_rearm=false"),
            pass.replace("rear_zero=true ", ""),
            pass.replace("raw_lifecycle=verified_fake", "raw_lifecycle=unverified"),
            pass.replace(" typed_stale=verified_fake", ""),
            pass.replace("typed_stale=verified_fake", "typed_stale=hardware_verified"),
            pass.replace("typed_stale=verified_fake", "typed_stale=verified_fake typed_stale=unknown"),
            pass.replace("attach=false", "attach=true"),
            pass.replace("no HID/XInput/device", "attached device"),
            format!("{pass}\nextra output after cleanup"),
            pass.replace(neutral, &format!("untrusted prefix {neutral}")),
        ] {
            assert!(!valid_flydigi_ds_software_report(&bad), "accepted: {bad}");
        }
    }

    #[test]
    fn generic_controller_assets_are_absent() {
        let app = test_app(&env::temp_dir());
        for path in ["/public-pad.svg", "/flydigi-apex5-generic.svg"] {
            assert_eq!(resource(&app, path, "").status(), 404);
        }
    }
    #[test]
    fn local_apex5_sidecar_route_is_opt_in_and_exact() {
        let default_app = test_app(&env::temp_dir());
        assert_eq!(resource(&default_app, "/apex5-local.png", "").status(), 404);
        assert!(!response_text(resource(&default_app, "/", "")).contains("local-apex5-art"));

        let mut app = test_app(&env::temp_dir());
        Arc::get_mut(&mut app)
            .expect("unique test app")
            .opt
            .local_apex5_art = Some(axum::body::Bytes::from_static(b"png"));
        let response = resource(&app, "/apex5-local.png", "");
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "image/png");
        assert_eq!(response_text(response), "png");
        let html = response_text(resource(&app, "/", ""));
        assert!(html.contains("local-apex5-art"));
        assert_eq!(resource(&app, "/apex5-local.png/extra", "").status(), 404);
        assert_eq!(resource(&app, "/local-art/apex5.png", "").status(), 404);
    }
    #[test]
    fn session_polling_does_not_wait_for_studio_operations() {
        let app = test_app(&env::temp_dir());
        let (tx, rx) = std::sync::mpsc::channel();
        let busy = app.lock();
        let polling = app.clone();
        let worker = std::thread::spawn(move || {
            let result = api(
                &polling,
                "GET",
                "/api/session",
                &Query::default(),
                "",
                Value::Null,
            );
            tx.send(result.unwrap().status()).unwrap();
        });
        let status = rx.recv_timeout(Duration::from_secs(1));
        drop(busy);
        worker.join().unwrap();
        assert_eq!(status.unwrap(), 200);
    }
    #[test]
    fn button_poll_does_not_reject_writes_or_overlap_device_changes() {
        let app = test_app(&env::temp_dir());
        let poll = app.poll_device().unwrap();
        let write = app.begin_operation().unwrap();
        assert!(app.device_io.try_lock().is_err());
        drop(poll);
        assert!(app.poll_device().is_none());
        let motor = app.claim_device();
        drop(write);
        assert!(app.poll_device().is_none());
        drop(motor);
        assert!(app.poll_device().is_some());
    }
    #[test]
    fn closing_rejects_audio_and_busy_writes_leave_reads_available() {
        let app = test_app(&env::temp_dir());
        let busy = app.begin_operation().unwrap();
        assert!(app.begin_operation().is_err());
        assert!(app.studio.try_lock().is_ok());
        assert!(api(&app, "GET", "/api/session", &Query::new(), "", Value::Null).is_ok());
        drop(busy);
        app.closing.store(true, Ordering::Release);
        for (method, path) in [
            ("GET", "/api/audio/processes"),
            ("POST", "/api/audio/preview"),
        ] {
            assert_eq!(
                api(&app, method, path, &Query::new(), "", Value::Null)
                    .unwrap_err()
                    .to_string(),
                "程序正在退出。"
            );
        }
    }
    #[test]
    fn audio_probe_gate_keeps_status_and_stop_responsive() -> Result<()> {
        let app = test_app(&env::temp_dir());
        let held = app.begin_probe()?;
        assert!(app.begin_probe().is_err());
        assert_eq!(call(&app, "GET", "/api/session", "", None), 200);
        assert_eq!(call(&app, "GET", "/api/status", "", None), 200);
        let audio = call_response(
            &app,
            "POST",
            "/api/audio/preview",
            r#"{"profile":{},"signal":"impact"}"#,
            None,
        );
        assert_eq!(audio.status(), 409);
        assert!(error_message(audio).contains("音频探针"));
        // A read-only enumeration uses a separate queue and is not rejected
        // while preview/start is busy.
        let list = app.begin_audio_list()?;
        drop(list);
        let stop = call_response(
            &app,
            "POST",
            "/api/session/stop",
            r#"{"sessionId":"550e8400-e29b-41d4-a716-446655440000"}"#,
            None,
        );
        assert_eq!(stop.status(), 409);
        assert_eq!(error_message(stop), "会话已结束。");
        drop(held);
        assert!(app.begin_probe().is_ok());
        Ok(())
    }
    #[test]
    fn audio_list_queue_is_independent_of_preview_and_start() -> Result<()> {
        let app = test_app(&env::temp_dir());
        let probe = app.begin_probe()?;
        let first = app.begin_audio_list()?;
        let (tx, rx) = std::sync::mpsc::channel();
        let waiting = app.clone();
        let worker = std::thread::spawn(move || {
            let _second = waiting.begin_audio_list().unwrap();
            tx.send(()).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        drop(first);
        rx.recv_timeout(Duration::from_secs(1)).unwrap();
        worker.join().unwrap();
        // The preview/start gate is still exclusive.
        assert!(app.begin_probe().is_err());
        drop(probe);
        assert!(app.begin_probe().is_ok());
        Ok(())
    }
    #[test]
    fn concurrent_audio_enumeration_requests_both_complete() -> Result<()> {
        struct ListStub;
        impl ListStub {
            fn new() -> Self {
                probe::set_test_list(Some((json!([]), Duration::from_millis(100))));
                Self
            }
        }
        impl Drop for ListStub {
            fn drop(&mut self) {
                probe::set_test_list(None);
            }
        }
        let _stub = ListStub::new();
        let app = test_app(&env::temp_dir());
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let mut workers = Vec::new();
        for path in ["/api/audio/processes", "/api/audio/default-playback"] {
            let app = app.clone();
            let barrier = barrier.clone();
            workers.push(std::thread::spawn(move || {
                barrier.wait();
                call(&app, "GET", path, "", None)
            }));
        }
        barrier.wait();
        for worker in workers {
            assert_eq!(worker.join().unwrap(), 200);
        }
        Ok(())
    }
    #[test]
    fn audio_probe_gate_rejects_session_start_before_device_claim() -> Result<()> {
        let root = env::temp_dir().join(format!("bt-http-probe-{}", Uuid::new_v4().simple()));
        fs::create_dir(&root)?;
        let app = test_app(&root);
        app.lock().devices.push(json!({
            "pid":"5173","id":"a","path":"fixture","shoulders":true,"direct":true,
            "nativeRhythm":true,"forceTriggers":true,"nativeButtons":true,"access":"ready"
        }));
        let query = Query::from([("deviceId".to_owned(), "a".to_owned())]);
        let profile = api(
            &app,
            "GET",
            "/api/devices/5173/profile",
            &query,
            "",
            Value::Null,
        )?;
        let tag = header(profile.headers(), "etag").to_owned();
        let held = app.begin_probe()?;
        let response = call_response(
            &app,
            "POST",
            "/api/session/start",
            r#"{"pid":"5173","mode":"audio","deviceId":"a"}"#,
            Some(tag.as_str()),
        );
        assert_eq!(response.status(), 409);
        assert!(error_message(response).contains("音频探针"));
        assert!(app.device_io.try_lock().is_ok());
        assert_eq!(call(&app, "GET", "/api/session", "", None), 200);
        drop(held);
        fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn closing_waits_for_inflight_probe_and_rejects_new_ones() -> Result<()> {
        let app = test_app(&env::temp_dir());
        let held = app.begin_probe()?;
        app.closing.store(true, Ordering::Release);
        let audio = call_response(&app, "GET", "/api/audio/processes", "", None);
        assert_eq!(audio.status(), 409);
        assert_eq!(error_message(audio), "程序正在退出。");
        assert_eq!(call(&app, "GET", "/api/session", "", None), 200);
        let (tx, rx) = std::sync::mpsc::channel();
        let waiting = app.clone();
        let worker = std::thread::spawn(move || {
            let _probe = waiting.wait_probe();
            tx.send(()).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        drop(held);
        rx.recv_timeout(Duration::from_secs(1)).unwrap();
        worker.join().unwrap();
        Ok(())
    }
    #[test]
    fn closing_waits_for_inflight_audio_list_and_rejects_new_ones() -> Result<()> {
        let app = test_app(&env::temp_dir());
        let held = app.begin_audio_list()?;
        app.closing.store(true, Ordering::Release);
        let audio = call_response(&app, "GET", "/api/audio/processes", "", None);
        assert_eq!(audio.status(), 409);
        assert_eq!(error_message(audio), "程序正在退出。");
        let (tx, rx) = std::sync::mpsc::channel();
        let waiting = app.clone();
        let worker = std::thread::spawn(move || {
            let _list = waiting.wait_audio_list();
            tx.send(()).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        drop(held);
        rx.recv_timeout(Duration::from_secs(1)).unwrap();
        worker.join().unwrap();
        Ok(())
    }
    #[test]
    fn options_without_start_at_login_preserve_current_values() -> Result<()> {
        let current = json!({
            "theme":"dark","closeAction":"tray","keepAwake":false,
            "startAtLogin":true,"playbackGains":{"pad":12}
        });
        let merged = merge_options(json!({"theme":"light"}), &current)?;
        assert_eq!(merged["theme"], "light");
        assert_eq!(merged["startAtLogin"], true);
        assert_eq!(merged["keepAwake"], false);
        assert_eq!(merged["playbackGains"], current["playbackGains"]);
        let merged = merge_options(json!({"startAtLogin":false}), &current)?;
        assert_eq!(merged["startAtLogin"], false);
        let merged = merge_options(json!({"StartAtLogin":false}), &current)?;
        assert_eq!(merged["startAtLogin"], false);
        Ok(())
    }
    #[test]
    fn pending_isolation_blocks_restart_motor_and_report_rate_writes() -> Result<()> {
        let root = env::temp_dir().join(format!("bt-http-iso-{}", Uuid::new_v4().simple()));
        fs::create_dir(&root)?;
        fs::write(root.join("isolation.json.bak"), b"{}")?;
        let app = test_app(&root);
        app.lock().devices.push(json!({
            "pid":"5126","id":"a","path":"fixture","access":"ready","nativeButtons":false
        }));
        for (method, path, body, tag) in [
            (
                "POST",
                "/api/session/start",
                r#"{"pid":"5126","mode":"audio","deviceId":"a"}"#,
                Some("\"tag\""),
            ),
            (
                "POST",
                "/api/test/motor",
                r#"{"pid":"5126","deviceId":"a","channel":0}"#,
                None,
            ),
            (
                "PUT",
                "/api/devices/5126/report-rate?deviceId=a",
                r#"{"rateHz":500}"#,
                None,
            ),
        ] {
            let response = call_response(&app, method, path, body, tag);
            assert_eq!(response.status(), 409, "{method} {path}");
            let bytes = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(axum::body::to_bytes(response.into_body(), usize::MAX))
                .unwrap();
            let error: Value = serde_json::from_slice(&bytes).unwrap();
            assert!(
                error["error"]
                    .as_str()
                    .unwrap()
                    .contains("隔离恢复尚未确认"),
                "{method} {path}: {error}"
            );
        }
        // Status reads and exit/stop paths stay available while recovery is pending.
        assert_eq!(call(&app, "GET", "/api/session", "", None), 200);
        let stop = call_response(
            &app,
            "POST",
            "/api/session/stop",
            r#"{"sessionId":"550e8400-e29b-41d4-a716-446655440000"}"#,
            None,
        );
        assert_eq!(stop.status(), 409);
        let bytes = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(axum::body::to_bytes(stop.into_body(), usize::MAX))
            .unwrap();
        let error: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(error["error"], "会话已结束。");
        fs::remove_file(root.join("isolation.json.bak"))?;
        fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn pure_source_mode_blocks_motor_test() -> Result<()> {
        let error = motor_test_guard(&json!({"sourceMode":"pure"})).unwrap_err();
        assert!(error.to_string().contains("纯净模式不发送测试震动"));
        motor_test_guard(&json!({"sourceMode":"custom"}))?;
        motor_test_guard(&json!({"sourceMode":"full"}))?;
        Ok(())
    }
    #[test]
    fn pure_source_mode_blocks_http_session_start_before_the_session_owner() -> Result<()> {
        let device = json!({"pid":"5173","id":"a","path":"fixture","input":true,
            "shoulders":true,"direct":true,"nativeRhythm":true,"forceTriggers":true,
            "dsBridge":{"policy":"S6"}});
        let pure = json!({"sourceMode":"pure","audioResponse":"rhythm",
            "grip":true,"audioGrip":true});
        let error = session_start_guard(&device, false, &pure).unwrap_err();
        assert!(error.to_string().contains("纯净模式"), "{error}");
        let custom = json!({"sourceMode":"custom","audioResponse":"rhythm",
            "grip":true,"audioGrip":true});
        session_start_guard(&device, false, &custom)?;
        // DualSense has its own profile and does not use sourceMode.
        session_start_guard(&device, true, &pure)?;
        Ok(())
    }
    #[test]
    fn pending_device_io_blocks_same_device_and_releases_after_timeout() -> Result<()> {
        let app = test_app(&env::temp_dir());
        app.lock().devices.push(json!({
            "pid":"5173","id":"a","path":"fixture","shoulders":true,"direct":true,
            "nativeRhythm":true,"forceTriggers":true,"nativeButtons":true,"access":"ready"
        }));
        let query = Query::from([("deviceId".to_owned(), "a".to_owned())]);
        let profile = api(
            &app,
            "GET",
            "/api/devices/5173/profile",
            &query,
            "",
            Value::Null,
        )?;
        let tag = header(profile.headers(), "etag");
        let hold = hardware::hold_device_for_test("a");
        for (method, path, body, tag) in [
            (
                "POST",
                "/api/session/start",
                r#"{"pid":"5173","mode":"audio","deviceId":"a"}"#,
                Some(tag),
            ),
            (
                "POST",
                "/api/test/motor",
                r#"{"pid":"5173","deviceId":"a","channel":0}"#,
                None,
            ),
        ] {
            let response = call_response(&app, method, path, body, tag);
            assert_eq!(response.status(), 409, "{method} {path}");
            assert!(
                error_message(response).contains("手柄正在执行其他操作"),
                "{method} {path}"
            );
            assert!(app.device_io.try_lock().is_ok(), "{method} {path}");
        }
        // Another device is unaffected by the pending I/O on "a".
        let other = call_response(
            &app,
            "POST",
            "/api/test/motor",
            r#"{"pid":"0000","deviceId":"b","channel":0}"#,
            None,
        );
        assert_eq!(other.status(), 404);
        drop(hold);
        // After the background I/O releases its permit, "a" reaches normal validation.
        let released = call_response(
            &app,
            "POST",
            "/api/test/motor",
            r#"{"pid":"0000","deviceId":"a","channel":0}"#,
            None,
        );
        assert_eq!(released.status(), 404);
        Ok(())
    }
    #[test]
    fn blocked_button_poll_reports_state_and_backoff() -> Result<()> {
        let app = test_app(&env::temp_dir());
        app.lock().devices.push(json!({
            "pid":"5173","id":"a","path":"fixture","shoulders":true,"direct":true,
            "nativeRhythm":true,"forceTriggers":true,"nativeButtons":true,"access":"ready"
        }));
        let hold = app.device_io.lock().unwrap_or_else(|e| e.into_inner());
        let response = call_response(&app, "GET", "/api/test/buttons/5173?deviceId=a", "", None);
        assert_eq!(response.status(), 200);
        let body = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(axum::body::to_bytes(response.into_body(), usize::MAX))
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["deviceId"], "a");
        assert_eq!(body["state"], "busy");
        assert_eq!(body["available"], false);
        assert_eq!(body["retryAfterMs"], 250);
        assert!(body["lastValidAgeMs"].is_null());
        assert!(body["buttons"].is_null());
        assert!(body["message"].as_str().unwrap().contains("其他设备操作"));
        drop(hold);

        let waiting = button_poll_blocked("a", "waiting", "请先停止会话并退出北通智控。", 1000);
        assert_eq!(waiting["state"], "waiting");
        assert_eq!(waiting["available"], false);
        assert_eq!(waiting["retryAfterMs"], 1000);
        assert!(waiting["lastValidAgeMs"].is_null());
        Ok(())
    }
    #[test]
    fn profile_round_trip_and_revision_guard() -> Result<()> {
        let root = env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&root)?;
        let app = App {
            root: root.clone(),
            opt: Launch::default(),
            build: String::new(),
            secret: String::new(),
            warning: None,
            visits: AtomicUsize::new(0),
            studio: Mutex::default(),
            operation: Mutex::default(),
            probe: Mutex::default(),
            audio_list: Mutex::default(),
            provider: Default::default(),
            device_io: Mutex::default(),
            keep_awake: Default::default(),
            closing: Default::default(),
            session: Default::default(),
        };
        let d = json!({"pid":"5173","id":"a","path":"fixture","shoulders":true,"direct":true,
            "nativeRhythm":true,"forceTriggers":true,"nativeButtons":true,"access":"ready"});
        app.lock().devices.push(d.clone());
        let path = "/api/devices/5173/profile";
        let q = Query::from([("deviceId".to_owned(), "a".to_owned())]);
        let mut p = config::defaults(&d)["profile"].clone();
        p["base"] = json!(27);
        let current = api(&app, "GET", path, &q, "", Value::Null)?;
        let tag = header(current.headers(), "etag");
        assert!(!tag.is_empty());
        assert_eq!(api(&app, "PUT", path, &q, "", p.clone())?.status(), 428);
        assert_eq!(api(&app, "PUT", path, &q, tag, p.clone())?.status(), 200);
        assert_eq!(config::read(&root, &d, "profile")?["base"], 27);
        assert_eq!(api(&app, "PUT", path, &q, tag, p)?.status(), 412);
        fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn policy() {
        let mut h = HeaderMap::new();
        h.insert("host", "localhost:8000".parse().unwrap());
        let test = |h: &HeaderMap, m| check(h, "/api/session", m, 8000, "test");
        assert_eq!(test(&h, "GET"), 401);
        h.insert("x-bt-haptics-token", "test".parse().unwrap());
        assert_eq!(test(&h, "GET"), 200);
        assert_eq!(test(&h, "POST"), 403);
        h.insert("x-bt-haptics-request", "1".parse().unwrap());
        h.insert(
            "content-type",
            "application/json; charset=utf-8".parse().unwrap(),
        );
        assert_eq!(test(&h, "POST"), 200);
        h.insert("origin", "http://example.com".parse().unwrap());
        assert_eq!(test(&h, "GET"), 403);
        h.remove("origin");
        h.append("host", "localhost:8000".parse().unwrap());
        assert_eq!(test(&h, "GET"), 403);
    }
    #[test]
    fn report_rate_route_reports_unsupported_model_and_rejects_invalid_rate() {
        let app = test_app(&env::temp_dir());
        app.lock().devices.push(json!({
            "pid":"5126","id":"a","path":"fixture","access":"ready","nativeButtons":false
        }));
        let response = call_response(
            &app,
            "GET",
            "/api/devices/5126/report-rate?deviceId=a",
            "",
            None,
        );
        assert_eq!(response.status(), 200);
        let body = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(axum::body::to_bytes(response.into_body(), usize::MAX))
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["supported"], false);
        assert!(body["rateHz"].is_null());
        assert!(body["message"].as_str().unwrap().contains("鲲鹏 70 6D"));
        for invalid in [r#"{"rateHz":750}"#, r#"{"rateHz":"500"}"#, r#"{}"#] {
            assert_eq!(
                call(
                    &app,
                    "PUT",
                    "/api/devices/5126/report-rate?deviceId=a",
                    invalid,
                    None
                ),
                400,
                "{invalid}"
            );
        }
        assert_eq!(
            call(
                &app,
                "GET",
                "/api/devices/5126/report-rate?deviceId=missing",
                "",
                None
            ),
            404
        );
    }
    #[test]
    fn report_rate_requires_explicit_exact_device_id() {
        let app = test_app(&env::temp_dir());
        for id in ["a", "b"] {
            app.lock().devices.push(json!({
                "pid":"5126","id":id,"path":"fixture","access":"ready","nativeButtons":false
            }));
        }
        for query in ["", "?deviceId=", "?deviceId=%20%09"] {
            let path = format!("/api/devices/5126/report-rate{query}");
            assert_eq!(call(&app, "GET", &path, "", None), 400, "{path}");
            assert_eq!(
                call(&app, "PUT", &path, r#"{"rateHz":500}"#, None),
                400,
                "{path}"
            );
        }
        assert_eq!(
            call(
                &app,
                "GET",
                "/api/devices/5126/report-rate?deviceId=c",
                "",
                None
            ),
            404
        );
        assert_eq!(
            call(
                &app,
                "GET",
                "/api/devices/5126/report-rate?deviceId=a",
                "",
                None
            ),
            200
        );
    }
    #[test]
    fn identity_and_privacy() {
        let mut studio = Studio::default();
        studio.devices.push(json!({
            "id":"a","pid":"5173","path":"secret","reportPath":"secret",
            "mappedPath":r"\\?\hid#vid_37d7&pid_2501&ig_00#secret",
            "containerId":"01".repeat(16),
            "hardwareCapabilities":{"mappedInput":{"source":"ig00-hid-mapped","descriptor":null}}
        }));
        studio.devices.push(json!({"id":"b","pid":"5173"}));
        assert!(studio.device("5173", None).is_err());
        let exposed = public(studio.device("5173", Some("a")).unwrap());
        assert_eq!(
            exposed,
            json!({
                "pid":"5173","id":"a","containerId":"01".repeat(16),
                "hardwareCapabilities":{"mappedInput":{"source":"ig00-hid-mapped","descriptor":null}}
            })
        );
        assert!(exposed.get("path").is_none());
        assert!(exposed.get("reportPath").is_none());
        assert!(exposed.get("mappedPath").is_none());
        assert!(!exposed.to_string().contains("secret"));
    }
    #[test]
    fn start_request_accepts_explicit_playback_endpoint_as_known_field() {
        let request: StartRequest = serde_json::from_value(json!({
            "pid":"5173","mode":"audio","deviceId":"a",
            "audioSourceScope":"system","audioEndpointId":"{headphones}"
        }))
        .unwrap();
        assert_eq!(request.audio_endpoint_id.as_deref(), Some("{headphones}"));
    }

    #[test]
    fn receiver_daily_api_never_scans_with_forged_scope_or_unissued_grant() {
        let app = test_app(Path::new("synthetic-receiver-process"));
        let q = Query::new();
        let body = json!({"pid":"2501","deviceId":"A".repeat(64),"mode":"audio","audioSourceScope":"process","audioProcessId":"12:34",
          "outputRoute":"receiverProcessV1","receiverBindingRevision":"B".repeat(64),"receiverConfirmation":"00000000-0000-4000-8000-000000000001"});
        for (key, value) in [
            ("audioSourceScope", json!("system")),
            ("audioProcessId", Value::Null),
            ("telemetryPort", json!(1234)),
            ("rearEndpointId", json!("forged")),
            ("audioEndpointId", json!("{headphones}")),
            ("mode", json!("dualsense")),
            ("receiverBindingRevision", json!("bad")),
        ] {
            let mut bad = body.clone();
            bad[key] = value;
            assert_eq!(
                api(&app, "POST", "/api/session/start", &q, "etag", bad)
                    .unwrap()
                    .status(),
                StatusCode::BAD_REQUEST
            );
        }
        let result = api(&app, "POST", "/api/session/start", &q, "etag", body);
        if daily_route_enabled() {
            assert!(result.is_err());
        } else {
            assert_eq!(result.unwrap().status(), StatusCode::BAD_REQUEST);
        }
        let malformed = json!({"path":"forged","deviceId":"A".repeat(64)});
        let result = api(
            &app,
            "POST",
            "/api/session/receiver-process/prepare",
            &q,
            "etag",
            malformed,
        );
        if daily_route_enabled() {
            assert!(result.is_err());
        } else {
            assert_eq!(result.unwrap().status(), StatusCode::NOT_FOUND);
        }
        assert!(!app.session().active());
    }

    #[test]
    fn receiver_validation_api_rejects_forged_or_unissued_authority_without_scanning() {
        let app = test_app(Path::new("synthetic-receiver-test"));
        let q = Query::new();
        let bogus = json!({"deviceId":"A".repeat(64),"audioSourceScope":"system","directGripCandidate":true,"labAvailable":true,"path":"supplied"});
        for action in ["prepare", "start"] {
            let result = api(
                &app,
                "POST",
                &format!("/api/session/receiver-validation/{action}"),
                &q,
                "",
                bogus.clone(),
            );
            #[cfg(not(feature = "wireless-receiver-lab"))]
            assert_eq!(result.unwrap().status(), StatusCode::NOT_FOUND);
            #[cfg(feature = "wireless-receiver-lab")]
            assert!(result.is_err());
        }
        let result = api(&app, "POST", "/api/session/start", &q, "", bogus);
        assert_eq!(result.unwrap().status(), StatusCode::BAD_REQUEST);
        assert!(!app.session().active());
    }

    fn test_app(root: &Path) -> Arc<App> {
        Arc::new(App {
            root: root.to_path_buf(),
            opt: Launch::default(),
            build: String::new(),
            secret: "secret".into(),
            warning: None,
            visits: AtomicUsize::new(0),
            studio: Mutex::default(),
            operation: Mutex::default(),
            probe: Mutex::default(),
            audio_list: Mutex::default(),
            provider: Default::default(),
            device_io: Mutex::default(),
            keep_awake: Default::default(),
            closing: Default::default(),
            session: Default::default(),
        })
    }
    fn call_response(
        app: &Arc<App>,
        method: &str,
        path: &str,
        body: &str,
        tag: Option<&str>,
    ) -> Response {
        let mut builder = axum::http::Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost")
            .header("x-bt-haptics-token", "secret");
        if matches!(method, "POST" | "PUT") {
            builder = builder
                .header("x-bt-haptics-request", "1")
                .header("content-type", "application/json");
        }
        if let Some(tag) = tag {
            builder = builder.header("if-match", tag);
        }
        let request = builder
            .body(axum::body::Body::from(body.to_owned()))
            .unwrap();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(serve(State(app.clone()), request))
    }
    fn call(app: &Arc<App>, method: &str, path: &str, body: &str, tag: Option<&str>) -> u16 {
        call_response(app, method, path, body, tag)
            .status()
            .as_u16()
    }
    fn error_message(response: Response) -> String {
        let bytes = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(axum::body::to_bytes(response.into_body(), usize::MAX))
            .unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()["error"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }
    fn response_text(response: Response) -> String {
        let bytes = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(axum::body::to_bytes(response.into_body(), usize::MAX))
            .unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }
    #[test]
    fn mapped_input_route_denies_session_attached_and_keeps_legacy_identity() {
        let root = env::temp_dir().join(format!("bt-http-mapped-{}", Uuid::new_v4().simple()));
        fs::create_dir(&root).unwrap();
        let app = test_app(&root);
        let id = "a".repeat(64);
        app.lock().devices.push(json!({
            "pid":"2501","id":id,"brand":"flydigi","provider":"flydigi",
            "access":"readonly","mappedPhysicalBindingVerified":true,
            "sessionAttached":true,"outputVerified":false,
            "mappedPath":r"\\?\hid#vid_37d7&pid_2501&ig_00#private"
        }));
        let response = call_response(
            &app,
            "GET",
            &format!("/api/test/input/2501?deviceId={id}"),
            "",
            None,
        );
        assert_eq!(response.status().as_u16(), 200);
        assert_eq!(response_text(response), "null");
        // An unknown/old identity is still rejected; the mapped route never
        // turns a browser alias into proof of a physical container.
        let response = call_response(&app, "GET", "/api/test/input/2501?deviceId=wrong", "", None);
        assert_ne!(response.status().as_u16(), 200);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn backup_errors_and_request_types_map_to_expected_status() -> Result<()> {
        let root = env::temp_dir().join(format!("bt-http-test-{}", Uuid::new_v4().simple()));
        fs::create_dir(&root).unwrap();
        let app = test_app(&root);
        let id = "a".repeat(64);
        let device = json!({"pid":"5173","id":id,"path":"fixture","shoulders":true,"direct":true,
            "nativeRhythm":true,"forceTriggers":true,"nativeButtons":true,"access":"ready"});
        app.lock().devices.push(device);
        assert_eq!(
            call(&app, "GET", "/api/devices/5173/backup/audio", "", None),
            404
        );
        assert_eq!(
            call(&app, "GET", "/api/devices/5173/backup/unknown", "", None),
            400
        );
        let base = r#"{"pid":"5173","mode":"audio","deviceId":"a"}"#;
        assert_eq!(call(&app, "POST", "/api/session/start", base, None), 428);
        for extra in [
            r#""isolatePhysical":false"#,
            r#""isolatePhysical":true"#,
            r#""isolatePhysical":"true""#,
            r#""isolatePhysical":1"#,
            r#""isolatePhysical":null"#,
        ] {
            let body = format!(r#"{{"pid":"5173","mode":"audio","deviceId":"a",{extra}}}"#);
            let expected = if extra.ends_with("false") { 428 } else { 400 };
            assert_eq!(
                call(&app, "POST", "/api/session/start", &body, None),
                expected,
                "{extra}"
            );
        }
        let wrong = r#"{"pid":5173,"mode":"audio","deviceId":"a"}"#;
        assert_eq!(call(&app, "POST", "/api/session/start", wrong, None), 400);
        for extra in [
            r#""path":"fixture""#,
            r#""dsBridge":{"policy":"S6"}"#,
            r#""channel":2"#,
            r#""nativeButtons":true"#,
        ] {
            let body = format!(r#"{{"pid":"5173","mode":"audio","deviceId":"a",{extra}}}"#);
            assert_eq!(
                call(&app, "POST", "/api/session/start", &body, None),
                400,
                "{extra}"
            );
        }

        assert_eq!(
            call(&app, "PUT", "/api/options", r#"{"theme":"dark"}"#, None),
            428
        );
        for body in [
            r#"{"startAtLogin":"yes"}"#,
            r#"{"startAtLogin":1}"#,
            r#"{"startAtLogin":null}"#,
            r#"{"theme":5}"#,
            r#"{"shortcut":{"padChord":-1}}"#,
        ] {
            assert_eq!(call(&app, "PUT", "/api/options", body, None), 400, "{body}");
        }
        let current = call_response(&app, "GET", "/api/options", "", None);
        let tag = current
            .headers()
            .get("etag")
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        let saved = call_response(
            &app,
            "PUT",
            "/api/options",
            r#"{"theme":"dark","closeAction":"tray"}"#,
            Some(&tag),
        );
        assert_eq!(saved.status(), 200);
        assert_eq!(
            call(
                &app,
                "PUT",
                "/api/options",
                r#"{"theme":"light"}"#,
                Some(&tag)
            ),
            412
        );
        let tag = saved
            .headers()
            .get("etag")
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            call(&app, "PUT", "/api/options", r#"{"theme":5}"#, Some(&tag)),
            400
        );

        for body in [
            r#"{"pid":"5173","deviceId":" ","channel":1}"#,
            r#"{"pid":"5173","deviceId":"a","channel":"1"}"#,
            r#"{"pid":"5173","deviceId":"a","channel":6}"#,
            r#"{"pid":5173,"deviceId":"a","channel":1}"#,
            r#"{"pid":"5173","deviceId":"a","channel":null}"#,
        ] {
            assert_eq!(
                call(&app, "POST", "/api/test/motor", body, Some("\"tag\"")),
                400,
                "{body}"
            );
        }
        assert_eq!(
            call(
                &app,
                "PUT",
                "/api/session/playback-gain",
                r#"{"playbackRevision":"550e8400-e29b-41d4-a716-446655440000","gain":25}"#,
                None
            ),
            400
        );
        assert_eq!(
            call(
                &app,
                "PUT",
                "/api/devices/5173/profile?sessionId=invalid",
                "{}",
                Some("\"tag\"")
            ),
            400
        );
        // Grip-only compatibility switch: request validation, stale version,
        // and an idempotent repeat without touching the hardware capability.
        assert_eq!(
            call(
                &app,
                "POST",
                "/api/devices/5173/grip-compatible",
                "{}",
                None
            ),
            428
        );
        for body in [
            r#"{"sessionId":"not-a-uuid"}"#,
            r#"{"sessionId":5}"#,
            r#"{"sessionId":""}"#,
            "[]",
        ] {
            assert_eq!(
                call(
                    &app,
                    "POST",
                    "/api/devices/5173/grip-compatible",
                    body,
                    Some("\"tag\"")
                ),
                400,
                "{body}"
            );
        }
        assert_eq!(
            call(
                &app,
                "POST",
                "/api/devices/5173/grip-compatible",
                r#"{"sessionId":null}"#,
                Some("\"stale\"")
            ),
            412
        );
        let device = app.lock().devices[0].clone();
        let current = config::read(&root, &device, "profile")?;
        let grip_only = config::grip_compatible(&device, &current)?;
        config::write(&root, &device, "profile", grip_only)?;
        let response = call_response(
            &app,
            "GET",
            &format!("/api/devices/5173/profile?deviceId={id}"),
            "",
            None,
        );
        let tag = response
            .headers()
            .get("etag")
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            call(
                &app,
                "POST",
                "/api/devices/5173/grip-compatible",
                r#"{"sessionId":null}"#,
                Some(&tag)
            ),
            200
        );
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
