// SPDX-License-Identifier: GPL-3.0-only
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
                        let menu = CreatePopupMenu();
                        for (id, label) in
                            [(1, "打开配置页面"), (2, "重启 USB 接收器…"), (3, "退出")]
                        {
                            AppendMenuW(menu, MF_STRING, id, wide(label).as_ptr());
                        }
                        let mut pos = POINT::default();
                        GetCursorPos(&mut pos);
                        SetForegroundWindow(hwnd);
                        let action = TrackPopupMenu(
                            menu,
                            TPM_RETURNCMD | TPM_RIGHTBUTTON,
                            pos.x,
                            pos.y,
                            0,
                            hwnd,
                            null_mut(),
                        );
                        DestroyMenu(menu);
                        PostMessageW(
                            hwnd,
                            match action {
                                1 => REOPEN,
                                2 => RESTART,
                                3 => WM_CLOSE,
                                _ => WM_NULL,
                            },
                            0,
                            0,
                        );
                    }
                    _ => (),
                }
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
fn open(app: Arc<App>) {
    if thread::Builder::new()
        .spawn(move || {
            let route = if app.opt.loopback() {
                "bridge-lab"
            } else {
                "release"
            };
            let url = format!(
                "http://127.0.0.1:{}/{route}/#bth-token={}",
                app.opt.port, app.secret
            );
            let n = app.visits.load(Ordering::Relaxed);
            for prefix in ["", "microsoft-edge:"] {
                if !prefix.is_empty() {
                    eprintln!("Trying Edge once")
                }
                let code = unsafe {
                    ShellExecuteW(
                        null_mut(),
                        wide("open").as_ptr(),
                        wide(&format!("{prefix}{url}")).as_ptr(),
                        null_mut(),
                        null_mut(),
                        SW_SHOWNORMAL,
                    )
                };
                if code as usize > 32 {
                    for _ in 0..50 {
                        thread::sleep(Duration::from_millis(100));
                        if app.visits.load(Ordering::Relaxed) != n {
                            eprintln!("Desktop browser reached");
                            return;
                        }
                    }
                }
            }
            alert("未收到浏览器访问，请检查默认浏览器后从托盘菜单重新打开配置页面。")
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
        app.session().stop(None)?;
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
            open(app.clone())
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
                REOPEN => open(app.clone()),
                WM_TIMER if activate.fired() => open(app.clone()),
                RESTART => {
                    let app = app.clone();
                    if thread::Builder::new()
                        .name("receiver-recovery".into())
                        .spawn(move || {
                            let result = (|| -> Result<()> {
                                let _operation = app.begin_operation()?;
                                ensure!(!app.session().active(), "请先停止当前会话。");
                                hardware::recover()?;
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
