// SPDX-License-Identifier: GPL-3.0-only
mod menu;
use super::*;
use platform::wide;
use std::{ptr::null_mut, sync::atomic::Ordering, thread, time::Instant};
use windows_sys::Win32::{
    Foundation::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Shell::*, WindowsAndMessaging::*},
};

const NOTIFY: u32 = WM_APP + 1;
const REOPEN: u32 = WM_APP + 2;
const RESTART: u32 = WM_APP + 3;
const SETTINGS: u32 = WM_APP + 5;
pub fn alert(text: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(text).as_ptr(),
            wide("BT-Haptics").as_ptr(),
            MB_OK | MB_SETFOREGROUND,
        );
    }
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            NOTIFY => {
                match l as u32 {
                    WM_LBUTTONUP => {
                        PostMessageW(hwnd, REOPEN, 0, 0);
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        menu::show(hwnd);
                    }
                    _ => (),
                }
                0
            }
            WM_MEASUREITEM if w == 0 => menu::measure(l),
            WM_DRAWITEM if w == 0 => menu::draw(l),
            WM_ENTERIDLE if w == MSGF_MENU as usize => {
                menu::round_popup(l as HWND);
                0
            }
            WM_CLOSE => {
                PostMessageW(hwnd, WM_APP + 4, 0, 0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}
fn open(app: Arc<App>, action: u32) {
    if thread::Builder::new()
        .spawn(move || {
            let route = if app.opt.loopback() {
                "bridge-lab"
            } else {
                "release"
            };
            let section = if action == SETTINGS { "drivers&" } else { "" };
            let url = format!(
                "http://127.0.0.1:{}/{route}/#{section}bth-token={}",
                app.opt.port, app.secret
            );
            let n = app.visits.load(Ordering::Relaxed);
            let code = unsafe {
                ShellExecuteW(
                    null_mut(),
                    wide("open").as_ptr(),
                    wide(&url).as_ptr(),
                    null_mut(),
                    null_mut(),
                    SW_SHOWNORMAL,
                )
            };
            if code as usize <= 32 {
                return alert("无法打开默认浏览器。请检查 Windows 的 HTTP 默认应用。");
            }
            // A slow browser startup must not send the token to a second browser.
            for _ in 0..120 {
                thread::sleep(Duration::from_millis(100));
                if app.visits.load(Ordering::Relaxed) != n {
                    eprintln!("Desktop browser reached");
                    return;
                }
                if app.closing.load(Ordering::Acquire) {
                    return;
                }
            }
            alert("未收到浏览器访问。请检查浏览器后从托盘菜单重新打开配置页面。")
        })
        .is_err()
    {
        alert("无法启动浏览器，请从托盘重试。");
    }
}
fn exit(app: &App) -> Result<()> {
    {
        let _operation = app.begin_operation()?;
        app.closing.store(true, Ordering::Release);
        let _probe = app.wait_probe();
        let _audio_list = app.wait_audio_list();
        app.session().stop(None)?;
        let provider = app
            .provider
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(mut host) = provider {
            host.stop();
            if !host.wait_reaped(Duration::from_secs(5)) {
                *app.provider.lock().unwrap_or_else(|e| e.into_inner()) = Some(host);
                bail!("未能确认分轨宿主已退出；请手动停止受信任的提供者。");
            }
            if host.status()["cleanupUnknown"] == true {
                alert("分轨宿主已退出，但外部提供者停止未确认。请手动停止该受信任程序。");
            }
        }
    }
    let start = Instant::now();
    while app.session().active() {
        ensure!(
            start.elapsed().as_secs() < session::ISOLATED_STOP_SECS + 5,
            "未能确认输出已停止，请检查手柄并重试退出。"
        );
        thread::sleep(Duration::from_millis(50));
    }
    let status = app.session().status();
    if status["state"] == "error" {
        alert(status["message"].as_str().unwrap_or_default())
    }
    Ok(())
}
pub fn run(app: Arc<App>, activate: Object) -> Result<()> {
    // Keep the Explorer callback and menu on one message-pump thread.
    unsafe {
        use windows_sys::Win32::UI::HiDpi::*;
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let module = GetModuleHandleW(null_mut());
        let class = wide("BT.Haptics.Desktop");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            lpszClassName: class.as_ptr(),
            hInstance: module,
            ..Default::default()
        };
        ensure!(RegisterClassW(&wc) != 0, "无法注册托盘窗口。");
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("BT-Haptics").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            module,
            null_mut(),
        );
        ensure!(!hwnd.is_null(), "无法创建托盘窗口。");
        let mut icon = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: NOTIFY,
            hIcon: LoadIconW(module, std::ptr::without_provenance(1)),
            ..Default::default()
        };
        let tip = wide(&format!("BT-Haptics {VERSION}"));
        icon.szTip[..tip.len()].copy_from_slice(&tip);
        let created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        let mut registered = Shell_NotifyIconW(NIM_ADD, &icon) != 0;
        if !registered {
            eprintln!("Windows 未能添加托盘图标")
        }
        if !app.opt.quiet {
            open(app.clone(), REOPEN)
        }
        SetTimer(hwnd, 1, 200, None);
        let mut msg = MSG::default();
        let mut retry = Instant::now();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == created {
                registered = false
            }
            if !registered && retry.elapsed().as_secs() >= 2 {
                registered = Shell_NotifyIconW(NIM_ADD, &icon) != 0
                    || Shell_NotifyIconW(NIM_MODIFY, &icon) != 0;
                retry = Instant::now();
                if !registered
                    && !app.opt.quiet
                    && MessageBoxW(
                        hwnd,
                        wide("托盘图标不可用。重试打开页面，或取消以退出。").as_ptr(),
                        class.as_ptr(),
                        MB_RETRYCANCEL,
                    ) == IDCANCEL
                {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
            }
            match msg.message {
                REOPEN | SETTINGS => open(app.clone(), msg.message),
                WM_TIMER if activate.fired() => open(app.clone(), REOPEN),
                RESTART => {
                    let app = app.clone();
                    if thread::Builder::new()
                        .name("receiver-recovery".into())
                        .spawn(move || {
                            let result = (|| -> Result<()> {
                                ensure!(!app.session().active(), "请先停止当前会话。");
                                hardware::recover(&app)?;
                                app.lock().scan(&app, true)?;
                                Ok(())
                            })();
                            if let Err(e) = result {
                                alert(&e.to_string())
                            }
                        })
                        .is_err()
                    {
                        alert("无法启动接收器恢复任务。")
                    }
                }
                m if m == WM_APP + 4 => match exit(&app) {
                    Ok(()) => break,
                    Err(e) => {
                        app.closing.store(false, Ordering::Release);
                        alert(&e.to_string())
                    }
                },
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        Shell_NotifyIconW(NIM_DELETE, &icon);
        DestroyWindow(hwnd);
    }
    Ok(())
}
