// SPDX-License-Identifier: GPL-3.0-only
//! Keep the system popup's focus, keyboard and dismissal handling, but paint
//! the rc.12 TrayMenu layout in logical pixels on the cursor's monitor.
use super::{REOPEN, RESTART, SETTINGS, wide};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Accessibility::*, Controls::*, HiDpi::*, WindowsAndMessaging::*},
};

struct Row {
    label: &'static str,
    height: i32,
    message: u32,
}

const DIVIDER: Row = Row {
    label: "",
    height: 9,
    message: WM_NULL,
};
const ROWS: [Row; 7] = [
    Row {
        label: "BT Haptics",
        height: 49 + 6,
        message: WM_NULL,
    },
    DIVIDER,
    Row {
        label: "打开配置页面",
        height: 37,
        message: REOPEN,
    },
    Row {
        label: "手柄防休眠设置…",
        height: 37,
        message: SETTINGS,
    },
    Row {
        label: "重启 USB 接收器…",
        height: 37,
        message: RESTART,
    },
    DIVIDER,
    Row {
        label: "退出",
        height: 37 + 6,
        message: WM_CLOSE,
    },
];

fn row(id: u32) -> Option<&'static Row> {
    ROWS.get(id.checked_sub(1)? as usize)
}

fn scale(px: i32, dpi: u32) -> i32 {
    // Apply the compact layout before rounding to the monitor's pixel grid.
    (px * dpi as i32 * 85 + 4800) / 9600
}

pub(super) unsafe fn show(hwnd: HWND) {
    unsafe {
        let mut pos = POINT::default();
        if GetCursorPos(&mut pos) == 0 {
            return;
        }
        let monitor = MonitorFromPoint(pos, MONITOR_DEFAULTTONEAREST);
        let (mut dpi, mut y) = (96, 96);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut y) < 0 {
            dpi = GetDpiForWindow(hwnd).max(96);
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        for (index, row) in ROWS.iter().enumerate() {
            let mut name = wide(row.label);
            let item = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_ID
                    | MIIM_FTYPE
                    | MIIM_DATA
                    | MIIM_STATE
                    | if row.message != WM_NULL {
                        MIIM_STRING
                    } else {
                        0
                    },
                fType: MFT_OWNERDRAW
                    | if row.message == WM_NULL {
                        MFT_SEPARATOR
                    } else {
                        0
                    },
                fState: if row.message == WM_NULL {
                    MFS_DISABLED
                } else {
                    MFS_ENABLED
                },
                wID: index as u32 + 1,
                dwTypeData: name.as_mut_ptr(),
                dwItemData: dpi as usize,
                ..Default::default()
            };
            if InsertMenuItemW(menu, u32::MAX, 1, &item) == 0 {
                DestroyMenu(menu);
                return;
            }
        }
        SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pos.x,
            pos.y,
            0,
            hwnd,
            null_mut(),
        );
        DestroyMenu(menu);
        // Posting even on cancel lets Explorer dismiss the next popup normally.
        PostMessageW(hwnd, row(id as u32).map_or(WM_NULL, |r| r.message), 0, 0);
    }
}

// WM_ENTERIDLE supplies the actual popup HWND after USER32 has sized it.
pub(super) unsafe fn round_popup(popup: HWND) {
    unsafe {
        let mut bounds = RECT::default();
        if popup.is_null() || GetWindowThreadProcessId(popup, null_mut()) != GetCurrentThreadId() {
            return;
        }
        let corners = DWMWCP_ROUND;
        if DwmSetWindowAttribute(
            popup,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&raw const corners).cast(),
            size_of_val(&corners) as u32,
        ) >= 0
            || GetWindowRect(popup, &mut bounds) == 0
        {
            return;
        }
        let diameter = scale(20, GetDpiForWindow(popup));
        let region = CreateRoundRectRgn(
            0,
            0,
            bounds.right - bounds.left + 1,
            bounds.bottom - bounds.top + 1,
            diameter,
            diameter,
        );
        if !region.is_null() && SetWindowRgn(popup, region, 1) == 0 {
            DeleteObject(region);
        }
    }
}

pub(super) unsafe fn measure(l: LPARAM) -> LRESULT {
    // SAFETY: WM_MEASUREITEM supplies a writable structure for this callback.
    let Some(item) = (unsafe { (l as *mut MEASUREITEMSTRUCT).as_mut() }) else {
        return 0;
    };
    let Some(row) = row(item.itemID) else {
        return 0;
    };
    let dpi = item.itemData as u32;
    // USER32 adds the checkmark gutter to owner-drawn menu widths.
    item.itemWidth =
        (scale(238, dpi) - unsafe { GetSystemMetricsForDpi(SM_CXMENUCHECK, dpi) }) as u32;
    item.itemHeight = scale(row.height, dpi) as u32;
    1
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    r as u32 | ((g as u32) << 8) | ((b as u32) << 16)
}

unsafe fn text(dc: HDC, label: &str, mut bounds: RECT, height: i32, bold: bool, color: COLORREF) {
    unsafe {
        let font = CreateFontW(
            -height,
            0,
            0,
            0,
            if bold { FW_BOLD } else { FW_NORMAL } as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.into(),
            0,
            0,
            CLEARTYPE_QUALITY.into(),
            0,
            windows_sys::w!("Segoe UI"),
        );
        let previous = SelectObject(dc, font);
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            wide(label).as_ptr(),
            -1,
            &mut bounds,
            DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        SelectObject(dc, previous);
        DeleteObject(font);
    }
}

pub(super) unsafe fn draw(l: LPARAM) -> LRESULT {
    // SAFETY: The system lends us the menu DC only for WM_DRAWITEM.
    let Some(item) = (unsafe { (l as *const DRAWITEMSTRUCT).as_ref() }) else {
        return 0;
    };
    let Some(row) = row(item.itemID) else {
        return 0;
    };
    let dc = item.hDC;
    let rect = item.rcItem;
    let s = |v| scale(v, item.itemData as u32);
    let inset = |dx, dy, height| RECT {
        left: rect.left + s(dx),
        top: rect.top + s(dy),
        right: rect.right - s(17),
        bottom: rect.top + s(dy + height),
    };
    unsafe {
        let saved = SaveDC(dc);
        if saved == 0 {
            return 0;
        }
        let mut contrast = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            (&raw mut contrast).cast(),
            0,
        );
        let color = |normal, system| {
            if contrast.dwFlags & HCF_HIGHCONTRASTON != 0 {
                GetSysColor(system)
            } else {
                normal
            }
        };
        let ink = color(rgb(38, 30, 37), COLOR_MENUTEXT);
        let brush = GetStockObject(DC_BRUSH);
        SelectObject(dc, brush);
        SelectObject(dc, GetStockObject(NULL_PEN));
        SetBkMode(dc, TRANSPARENT as i32);
        SetDCBrushColor(dc, color(rgb(255, 255, 255), COLOR_MENU));
        FillRect(dc, &rect, brush);
        if row.label.is_empty() {
            let mut line = inset(17, 0, 0);
            line.top = (rect.top + rect.bottom) / 2;
            line.bottom = line.top + 1;
            SetDCBrushColor(dc, color(rgb(235, 230, 235), COLOR_MENUTEXT));
            FillRect(dc, &line, brush);
        } else if row.message == WM_NULL {
            let icon = LoadIconW(
                GetModuleHandleW(null_mut()),
                std::ptr::without_provenance(1),
            );
            DrawIconEx(
                dc,
                rect.left + s(17),
                rect.top + s(14),
                icon,
                s(32),
                s(32),
                0,
                null_mut(),
                DI_NORMAL,
            );
            text(dc, row.label, inset(58, 11, 21), s(14), true, ink);
            text(
                dc,
                "本地配置服务",
                inset(58, 32, 18),
                s(12),
                false,
                color(rgb(106, 96, 105), COLOR_MENUTEXT),
            );
        } else {
            let selected = item.itemState & ODS_SELECTED != 0;
            if selected {
                SetDCBrushColor(dc, color(rgb(248, 236, 239), COLOR_HIGHLIGHT));
                RoundRect(
                    dc,
                    rect.left + s(12),
                    rect.top + s(2),
                    rect.right - s(12),
                    rect.top + s(35),
                    s(14),
                    s(14),
                );
            }
            let fg = if selected {
                color(rgb(145, 41, 69), COLOR_HIGHLIGHTTEXT)
            } else {
                ink
            };
            text(dc, row.label, inset(20, 0, 37), s(14), false, fg);
        }
        RestoreDC(dc, saved);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tray_commands_and_spacing() {
        let commands: Vec<_> = ROWS
            .iter()
            .filter(|r| r.message != WM_NULL)
            .map(|r| (r.label, r.message))
            .collect();
        assert_eq!(
            commands,
            [
                ("打开配置页面", REOPEN),
                ("手柄防休眠设置…", SETTINGS),
                ("重启 USB 接收器…", RESTART),
                ("退出", WM_CLOSE)
            ]
        );
        assert!(row(0).is_none());
        assert_eq!(ROWS.iter().map(|r| r.height).sum::<i32>(), 227);
        assert_eq!(scale(238, 144), 303);
        assert_eq!(scale(37, 96), 31);
        assert_eq!(scale(14, 96), 12);
    }
}
