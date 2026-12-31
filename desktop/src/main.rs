// SPDX-License-Identifier: GPL-3.0-only
#![windows_subsystem = "windows"]
#![recursion_limit = "256"]
mod apex_art;
mod apex_provider;
#[allow(dead_code)]
#[path = "../../engine/src/capability.rs"]
mod capability;
mod config;
mod flydigi_catalog;
#[path = "../../engine/src/flydigi_lease.rs"]
mod flydigi_lease;
mod game_detection;
mod hardware;
mod http;
mod isolation_recovery;
mod platform;
mod probe;
mod session;
mod tray;
use anyhow::{Context, Result, bail, ensure};
use axum::body::Bytes;
use platform::Object;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, OnceLock, atomic::AtomicUsize},
    time::Duration,
};
use uuid::Uuid;
include!(concat!(env!("OUT_DIR"), "/bundle.rs"));

const VERSION: &str = env!("CARGO_PKG_VERSION");
static ENGINE_PATH: OnceLock<PathBuf> = OnceLock::new();
fn engine() -> &'static Path {
    ENGINE_PATH.get().expect("engine must precede server")
}
fn hidden(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    cmd.creation_flags(0x08000000);
    cmd
}
fn digest(bytes: &[u8]) -> String {
    hex::encode_upper(Sha256::digest(bytes))
}
const LOCAL_APEX5_LEN: usize = 146667;
const LOCAL_APEX5_WIDTH: u32 = 492;
const LOCAL_APEX5_HEIGHT: u32 = 340;
const LOCAL_APEX5_SHA256: &str = "923464E07DABE43A2FEB8B2606337B5A5968B4562B69F3A2730066E6FCF4F320";

fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_type().is_symlink() || (meta.file_attributes() & 0x400) != 0
}

pub(crate) fn validate_local_apex5_art_with(
    bytes: &[u8],
    expected_len: usize,
    expected_width: u32,
    expected_height: u32,
    expected_sha256: &str,
) -> bool {
    if bytes.len() < 24 || bytes.len() != expected_len {
        return false;
    }
    if &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[8..16] != b"\0\0\0\rIHDR" {
        return false;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().expect("four bytes"));
    let height = u32::from_be_bytes(bytes[20..24].try_into().expect("four bytes"));
    width == expected_width
        && height == expected_height
        && digest(bytes).eq_ignore_ascii_case(expected_sha256)
}

pub(crate) fn validate_local_apex5_art(bytes: &[u8]) -> bool {
    validate_local_apex5_art_with(
        bytes,
        LOCAL_APEX5_LEN,
        LOCAL_APEX5_WIDTH,
        LOCAL_APEX5_HEIGHT,
        LOCAL_APEX5_SHA256,
    )
}

fn load_local_apex5_art(exe: &Path) -> Option<Bytes> {
    let folder = exe.parent()?.join("local-art");
    let folder_meta = fs::symlink_metadata(&folder).ok()?;
    if !folder_meta.is_dir() || is_reparse_or_symlink(&folder_meta) {
        return None;
    }
    let path = folder.join("apex5.png");
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || is_reparse_or_symlink(&meta) || meta.len() != LOCAL_APEX5_LEN as u64 {
        return None;
    }
    let mut file = fs::File::open(&path).ok()?;
    let mut bytes = Vec::with_capacity(LOCAL_APEX5_LEN);
    let read = std::io::Read::by_ref(&mut file)
        .take(LOCAL_APEX5_LEN as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if read != LOCAL_APEX5_LEN || !validate_local_apex5_art(&bytes) {
        return None;
    }
    Some(Bytes::from(bytes))
}
fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", Uuid::new_v4().simple()));
    let mut file = fs::File::create_new(&tmp)?;
    let r = (|| -> std::io::Result<()> {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        for retry in 0..6 {
            match fs::rename(&tmp, path) {
                Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                    std::thread::sleep(Duration::from_millis(10 << retry))
                }
                other => return other,
            }
        }
        fs::rename(&tmp, path)
    })();
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(r?)
}
fn unpack(folder: &Path, (name, bytes): (&str, &[u8])) -> Result<PathBuf> {
    ensure!(
        !bytes.is_empty(),
        "缺少内置组件 {name}，请使用发布脚本重新构建。"
    );
    fs::create_dir_all(folder)?;
    let path = folder.join(name);
    let valid = || fs::read(&path).is_ok_and(|v| v == bytes);
    if !valid() {
        atomic_write(&path, bytes)?;
        ensure!(valid(), "{name} 校验失败。")
    }
    Ok(path)
}
struct Token {
    file: PathBuf,
    secret: String,
}
impl Token {
    fn create(root: &Path) -> Result<Self> {
        let mut random = [0u8; 24];
        getrandom::fill(&mut random).map_err(|_| anyhow::anyhow!("无法生成本地令牌。"))?;
        let secret = hex::encode(random);
        let file = root.join("api-token.txt");
        atomic_write(&file, secret.as_bytes())?;
        Ok(Self { file, secret })
    }
}
impl Drop for Token {
    fn drop(&mut self) {
        use windows_sys::Win32::Storage::FileSystem::*;
        if let Ok(mut f) = fs::OpenOptions::new()
            .access_mode(0x80010000)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .open(&self.file)
        {
            let mut data = String::new();
            if (&mut f).take(128).read_to_string(&mut data).is_ok() && data.trim() == self.secret {
                let flag = 1i32;
                unsafe {
                    SetFileInformationByHandle(
                        f.as_raw_handle(),
                        FileDispositionInfo,
                        (&flag as *const i32).cast(),
                        4,
                    );
                }
            }
        }
    }
}
#[derive(Default)]
struct Launch {
    port: u16,
    quiet: bool,
    help: bool,
    native: bool,
    isolated: bool,
    cycle: bool,
    bridge: Option<PathBuf>,
    local_apex5_art: Option<Bytes>,
}
impl Launch {
    fn parse(args: impl IntoIterator<Item = String>, port: u16) -> Result<Self> {
        let mut opt = Self {
            port,
            ..Self::default()
        };
        let mut startup = false;
        let mut iter = args.into_iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--port" => {
                    opt.port = iter
                        .next()
                        .and_then(|s| s.parse().ok())
                        .filter(|n| *n >= 1024)
                        .context("--port 需要 1024 至 65535 之间的整数。")?
                }
                "--startup" => {
                    opt.quiet = true;
                    startup = true
                }
                "--no-browser" => opt.quiet = true,
                "--help" | "-h" => opt.help = true,
                "--cycle-port" => opt.cycle = true,
                "--isolated" if cfg!(feature = "full") && !opt.isolated && opt.bridge.is_none() => {
                    opt.isolated = true
                }
                "--ds-loopback-preview" | "--ds-native-preview" | "--ds-isolated-preview"
                    if cfg!(any(feature = "full", feature = "lab"))
                        && !opt.isolated
                        && opt.bridge.is_none() =>
                {
                    let p = PathBuf::from(iter.next().context("需要指定桥接程序路径。")?);
                    ensure!(
                        p.is_absolute()
                            && p.is_file()
                            && p.file_name().is_some_and(
                                |s| s.eq_ignore_ascii_case("KunpengBridge.Preview.exe")
                            )
                            && p.with_file_name("libVIIPER.dll").is_file(),
                        "请指定带有 libVIIPER.dll 的 KunpengBridge.Preview.exe 绝对路径。"
                    );
                    opt.native = arg != "--ds-loopback-preview";
                    opt.isolated = arg == "--ds-isolated-preview";
                    opt.bridge = Some(p);
                }
                _ => bail!("无效或冲突的启动参数 {arg}，请使用 --help 查看可用参数。"),
            }
        }
        ensure!(
            !opt.cycle || opt.isolated,
            "--cycle-port 需要显式启用隔离。"
        );
        ensure!(
            !startup || (!opt.isolated && opt.bridge.is_none()),
            "桥接实验不能设置为开机启动。"
        );
        if opt.bridge.is_none() {
            opt.native = cfg!(feature = "full")
        }
        Ok(opt)
    }
    fn loopback(&self) -> bool {
        !self.native && self.bridge.is_some()
    }
    fn classes(&self) -> String {
        let mut s = "public-release".to_owned();
        for (flag, class) in [
            (self.native, " bridge-native"),
            (self.isolated, " bridge-isolated"),
            (self.cycle, " bridge-cycle"),
            (cfg!(feature = "local-art"), " local-art"),
            (self.local_apex5_art.is_some(), " local-apex5-art"),
        ] {
            if flag {
                s.push_str(class)
            }
        }
        s
    }
}
#[derive(Default)]
struct Studio {
    devices: Vec<Value>,
}
struct App {
    root: PathBuf,
    opt: Launch,
    build: String,
    secret: String,
    warning: Option<isolation_recovery::Notice>,
    visits: AtomicUsize,
    studio: Mutex<Studio>,
    operation: Mutex<()>,
    probe: Mutex<()>,
    audio_list: Mutex<()>,
    provider: Arc<Mutex<Option<apex_provider::ProviderHost>>>,
    device_io: Mutex<()>,
    keep_awake: hardware::KeepAwake,
    closing: std::sync::atomic::AtomicBool,
    session: std::sync::RwLock<session::Session>,
}
impl App {
    // Writes serialize the ETag check with the change, without blocking readers.
    fn begin_operation(&self) -> Result<std::sync::MutexGuard<'_, ()>> {
        let guard = match self.operation.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => bail!("其他操作正在进行，请稍后重试。"),
        };
        ensure!(
            !self.closing.load(std::sync::atomic::Ordering::Acquire),
            "程序正在退出。"
        );
        Ok(guard)
    }
    // Button polls yield to a pending device change. A start or motor test
    // can wait for the current bounded query, without rejecting config writes.
    fn claim_device(&self) -> std::sync::MutexGuard<'_, ()> {
        self.device_io.lock().unwrap_or_else(|e| e.into_inner())
    }
    // Audio probes are serialized separately so status reads and session stop
    // stay responsive. Session start and exit take this gate as well.
    fn begin_probe(&self) -> Result<std::sync::MutexGuard<'_, ()>> {
        let guard = match self.probe.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => bail!("音频探针正在运行，请稍后重试。"),
        };
        ensure!(
            !self.closing.load(std::sync::atomic::Ordering::Acquire),
            "程序正在退出。"
        );
        Ok(guard)
    }
    fn wait_probe(&self) -> std::sync::MutexGuard<'_, ()> {
        self.probe.lock().unwrap_or_else(|e| e.into_inner())
    }
    // Read-only audio enumerations queue on their own gate so they never take
    // the preview/start gate. Exit waits for both gates.
    fn begin_audio_list(&self) -> Result<std::sync::MutexGuard<'_, ()>> {
        ensure!(
            !self.closing.load(std::sync::atomic::Ordering::Acquire),
            "程序正在退出。"
        );
        let guard = self.audio_list.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(
            !self.closing.load(std::sync::atomic::Ordering::Acquire),
            "程序正在退出。"
        );
        Ok(guard)
    }
    fn wait_audio_list(&self) -> std::sync::MutexGuard<'_, ()> {
        self.audio_list.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn poll_device(&self) -> Option<std::sync::MutexGuard<'_, ()>> {
        let guard = match self.device_io.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        if matches!(
            self.operation.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ) {
            return None;
        }
        Some(guard)
    }
    fn session(&self) -> std::sync::RwLockReadGuard<'_, session::Session> {
        self.session.read().unwrap_or_else(|e| e.into_inner())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Studio> {
        self.studio.lock().unwrap_or_else(|e| e.into_inner())
    }
}
pub(crate) const ISOLATION_RECOVERY_BLOCKED: &str =
    "上次的手柄隔离恢复尚未确认，请先运行恢复工具并重启完整版。";
pub(crate) fn isolation_pending(root: &Path) -> bool {
    ["isolation.json", "isolation.json.bak"]
        .iter()
        .any(|name| root.join(name).try_exists().unwrap_or(true))
}
fn launch(mut opt: Launch, exe: &Path) -> Result<i32> {
    // Read exact local artwork only. A standalone launcher can use the installed
    // Space Station image; neither optional path writes or distributes OEM data.
    opt.local_apex5_art = load_local_apex5_art(exe).or_else(apex_art::installed);
    let (_instance, first) =
        Object::mutex(r"Local\BTHaptics.Web.Instance").context("启动阶段：建立本地单实例互斥锁")?;
    let activate = Object::event(r"Local\BTHaptics.Web.Show", false)
        .context("启动阶段：建立本地窗口唤醒事件")?;
    let build =
        digest(&fs::read(exe).with_context(|| format!("启动阶段：读取启动器 {}", exe.display()))?);
    let id = format!(
        r"Local\BT.Desktop.{}.{}.{}.{}",
        opt.port,
        build,
        opt.classes(),
        opt.loopback()
    );
    if !first {
        let (_, different) = Object::mutex(&id).context("启动阶段：核对本地实例版本与模式")?;
        if different {
            let message = "已有不同版本、端口或模式的实例，请先停止会话并从托盘退出。";
            eprintln!("{message}");
            if !opt.quiet {
                tray::alert(message)
            }
            return Ok(2);
        }
        if !opt.quiet {
            activate.signal()
        }
        return Ok(0);
    }
    let root = config::data_dir();
    let engine_dir = root.join("rust-engine").join(digest(ENGINE.1));
    let eng = unpack(&engine_dir, ENGINE).with_context(|| {
        format!(
            "启动阶段：校验或解包引擎 {}",
            engine_dir.join(ENGINE.0).display()
        )
    })?;
    ENGINE_PATH.set(eng).unwrap();
    let mut warning = None;
    if opt.native && opt.bridge.is_none() {
        let dir = root.join("ds-bridge").join(&build[..32]);
        unpack(&dir, VIIPER).with_context(|| {
            format!("启动阶段：校验或解包组件 {}", dir.join(VIIPER.0).display())
        })?;
        let bridge = unpack(&dir, PAD)
            .with_context(|| format!("启动阶段：校验或解包桥接 {}", dir.join(PAD.0).display()))?;
        let data_dir = root.to_string_lossy().into_owned();
        if isolation_pending(&root)
            && let Err(error) = probe::recover_pending(&bridge, &data_dir)
        {
            warning = Some(isolation_recovery::Notice::after_failure(
                &root,
                &digest(PAD.1),
                &error,
            ));
        }
        opt.bridge = Some(bridge);
    }
    let _token = Token::create(&root)
        .with_context(|| format!("启动阶段：创建当前用户会话文件（目录：{}）", root.display()))?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .enable_all()
        .build()
        .context("启动阶段：创建本地服务运行时")?;
    let listener = rt
        .block_on(tokio::net::TcpListener::bind(("127.0.0.1", opt.port)))
        .with_context(|| format!("启动阶段：绑定本机配置服务 127.0.0.1:{}", opt.port))?;
    let app = Arc::new(App {
        root,
        opt,
        build,
        secret: _token.secret.clone(),
        warning,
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
    });
    hardware::KeepAwake::start(&app);
    let router = axum::Router::new()
        .fallback(http::serve)
        .with_state(app.clone());
    let server = rt.spawn(async move { axum::serve(listener, router).await });
    let (_identity, _) = Object::mutex(&id).context("启动阶段：核对本地实例版本与模式")?;
    let result = tray::run(app, activate).context("启动阶段：初始化托盘窗口或打开配置页");
    server.abort();
    rt.shutdown_timeout(Duration::from_secs(2));
    result.map(|()| 0)
}
fn encode_cli(args: &[String]) -> Option<std::process::ExitCode> {
    let read = |path: &str| {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    };
    let (device, profile) = match args {
        [flag, device] if flag == "--encode-defaults" => {
            let device = read(device)?;
            let profile = config::defaults(&device)["profile"].clone();
            (device, profile)
        }
        [flag, device, profile] if flag == "--encode-settings" => (read(device)?, read(profile)?),
        _ => return None,
    };
    let profile = config::normalize(&device, profile);
    if config::validate(&profile).is_err() {
        return Some(2.into());
    }
    let Ok(bytes) = config::settings(&device, &profile, 0, 0) else {
        return Some(2.into());
    };
    let _ = writeln!(std::io::stdout(), "{}", hex::encode_upper(bytes));
    Some(0.into())
}
fn startup_error(e: &anyhow::Error, exe: &Path, rid: Option<u32>) -> String {
    let mut detail = format!("{e:#}");
    let denied = e.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|err| err.kind() == std::io::ErrorKind::PermissionDenied)
    });
    // SECURITY_MANDATORY_MEDIUM_RID = 0x2000. Never relaunch/elevate or relax ACLs.
    if denied && rid.is_some_and(|value| value < 0x2000) {
        detail.push_str(&format!("\n\nWindows 正以低完整性运行此启动器，无法写入普通用户位置或打开受保护的对象。\n当前文件：{}\n请从普通本地用户目录运行已验证的启动器副本。无需管理员权限，也不必修改安全设置。", exe.display()));
    }
    detail
}

fn main() -> std::process::ExitCode {
    let Ok(exe) = env::current_exe() else {
        return 1.into();
    };
    let args: Vec<String> = env::args().skip(1).collect();
    if let Some(code) = encode_cli(&args) {
        return code;
    }
    let opt = match Launch::parse(args, config::port(exe.parent().unwrap())) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return 2.into();
        }
    };
    if opt.help {
        tray::alert(
            "BT-Haptics\n--port <端口>  默认 18821\n--no-browser  仅启动本地服务\n--startup  登录时驻留托盘\n--isolated  兼容模式下临时隔离实体手柄\n--cycle-port  隔离时重连接收器",
        );
        return 0.into();
    }
    let quiet = opt.quiet;
    match launch(opt, &exe) {
        Ok(n) => (n as u8).into(),
        Err(e) => {
            let detail = startup_error(&e, &exe, platform::integrity_rid());
            eprintln!("{detail}");
            if !quiet {
                tray::alert(&detail)
            }
            1.into()
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_errors_keep_original_stage_and_only_explain_a_real_low_integrity_denial() {
        let exe = Path::new(r"C:\Launcher\BT-Haptics.exe");
        let err = anyhow::Error::from(std::io::Error::from_raw_os_error(5))
            .context("创建当前用户会话文件");
        let detail = startup_error(&err, exe, Some(0x1000));
        assert!(
            detail.contains("创建当前用户会话文件")
                && detail.contains("低完整性")
                && detail.contains("BT-Haptics.exe")
        );
        for rid in [None, Some(0x2000), Some(0x3000)] {
            assert!(!startup_error(&err, exe, rid).contains("低完整性"));
        }
        let missing = anyhow::Error::from(std::io::Error::from_raw_os_error(2));
        assert!(!startup_error(&missing, exe, Some(0x1000)).contains("低完整性"));
        assert!(platform::integrity_rid().is_some());
    }
    #[test]
    fn launch_boundaries() {
        for args in [
            vec!["--cycle-port"],
            vec!["--port", "1023"],
            vec!["--startup", "--isolated"],
            vec!["--bad"],
        ] {
            assert!(Launch::parse(args.into_iter().map(String::from), 18821).is_err())
        }
    }
    #[test]
    fn old_token_does_not_delete_new_owner() -> Result<()> {
        let root = env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&root)?;
        let a = Token::create(&root)?;
        let b = Token::create(&root)?;
        drop(a);
        assert_eq!(fs::read_to_string(&b.file)?, b.secret);
        drop(b);
        fs::remove_dir(root)?;
        Ok(())
    }
    #[test]
    fn local_apex5_validation_requires_exact_png_shape_and_hash() -> Result<()> {
        let mut bytes = vec![0u8; 128];
        bytes[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        bytes[8..16].copy_from_slice(b"\0\0\0\rIHDR");
        bytes[16..20].copy_from_slice(&492u32.to_be_bytes());
        bytes[20..24].copy_from_slice(&340u32.to_be_bytes());
        let sha = digest(&bytes);
        assert!(validate_local_apex5_art_with(
            &bytes,
            bytes.len(),
            492,
            340,
            &sha
        ));
        assert!(!validate_local_apex5_art_with(
            &bytes,
            bytes.len() + 1,
            492,
            340,
            &sha
        ));
        assert!(!validate_local_apex5_art_with(
            &bytes,
            bytes.len(),
            493,
            340,
            &sha
        ));
        assert!(!validate_local_apex5_art_with(
            &bytes,
            bytes.len(),
            492,
            341,
            &sha
        ));
        assert!(!validate_local_apex5_art_with(
            &bytes,
            bytes.len(),
            492,
            340,
            &"0".repeat(64)
        ));
        let mut bad_signature = bytes.clone();
        bad_signature[0] = 0;
        assert!(!validate_local_apex5_art_with(
            &bad_signature,
            bad_signature.len(),
            492,
            340,
            &sha
        ));

        let mut launch = Launch::default();
        assert!(!launch.classes().contains("local-apex5-art"));
        launch.local_apex5_art = Some(Bytes::from_static(b"x"));
        assert!(launch.classes().contains("local-apex5-art"));

        let root = env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&root)?;
        let exe = root.join("BT-Haptics.exe");
        assert!(load_local_apex5_art(&exe).is_none());
        fs::create_dir(root.join("local-art"))?;
        fs::write(root.join("local-art").join("apex5.png"), b"invalid")?;
        assert!(load_local_apex5_art(&exe).is_none());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
