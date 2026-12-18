use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DeleteDC,
    DeleteObject, DrawTextW, EndPaint, EnumDisplayMonitors, FillRect, GetDC, GetMonitorInfoW,
    InvalidateRect, ReleaseDC, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER,
    FF_SWISS, FW_SEMIBOLD, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW, OUT_DEFAULT_PRECIS,
    PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, RegisterClassExW, SetLayeredWindowAttributes, SetWindowPos,
    ShowWindow, UpdateLayeredWindow, HWND_TOPMOST, LWA_ALPHA, MONITORINFOF_PRIMARY, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNA, ULW_ALPHA, WM_ERASEBKGND, WM_PAINT, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP,
};

use crate::renderer::skia::RenderedFrame;

#[derive(Debug, Clone)]
pub struct MonitorInfo {
    pub id: String,
    pub label: String,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub is_primary: bool,
}

unsafe extern "system" fn enum_monitor_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let list = unsafe { &mut *(data.0 as *mut Vec<MonitorInfo>) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(hmon, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) }
        .as_bool()
    {
        let r = info.monitorInfo.rcMonitor;
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let id = String::from_utf16_lossy(&info.szDevice[..len]);
        let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
        let w = (r.right - r.left).max(1);
        let h = (r.bottom - r.top).max(1);
        let label = if is_primary {
            format!("Principal ({w}x{h})")
        } else {
            format!("Monitor {} ({w}x{h})", list.len() + 1)
        };
        list.push(MonitorInfo {
            id,
            label,
            left: r.left,
            top: r.top,
            width: w,
            height: h,
            is_primary,
        });
    }
    BOOL(1)
}

pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut list = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(enum_monitor_cb),
            LPARAM(&mut list as *mut Vec<MonitorInfo> as isize),
        );
    }
    if list.is_empty() {
        list.push(MonitorInfo {
            id: "PRIMARY".to_string(),
            label: "Principal (1920x1080)".to_string(),
            left: 0,
            top: 0,
            width: 1920,
            height: 1080,
            is_primary: true,
        });
    }
    list
}

pub fn resolve_monitor<'a>(monitors: &'a [MonitorInfo], id: Option<&str>) -> &'a MonitorInfo {
    if let Some(target) = id
        && let Some(m) = monitors.iter().find(|m| m.id == target)
    {
        return m;
    }
    monitors
        .iter()
        .find(|m| m.is_primary)
        .unwrap_or(&monitors[0])
}

pub const OVERLAY_CLASS_NAME: PCWSTR = w!("DashXOverlayWindow");
const TOAST_CLASS_NAME: PCWSTR = w!("DashXOsdToastWindow");

/// # Safety
/// `wnd_proc` must be a valid Win32 window procedure on the current thread.
pub unsafe fn create_overlay_window(
    wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) -> Result<HWND, String> {
    let hinstance =
        unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandleW: {e}"))?;
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: OVERLAY_CLASS_NAME,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&wc) };

    let ex_style =
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    unsafe {
        CreateWindowExW(
            ex_style,
            OVERLAY_CLASS_NAME,
            w!("DashX Overlay"),
            WS_POPUP,
            0,
            0,
            128,
            128,
            None,
            None,
            hinstance,
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW overlay: {e}"))
}

/// # Safety
/// `hwnd` must be a valid `WS_EX_LAYERED` window handle.
pub unsafe fn update_layered_frame(
    hwnd: HWND,
    frame: &RenderedFrame,
    monitor: &MonitorInfo,
    offset_x: i32,
    offset_y: i32,
) {
    let w = frame.width as i32;
    let h = frame.height as i32;
    let x = monitor.left + (monitor.width / 2) - (w / 2) + offset_x;
    let y = monitor.top + (monitor.height / 2) - (h / 2) + offset_y;

    let screen_dc = unsafe { GetDC(None) };
    let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits_ptr: *mut c_void = std::ptr::null_mut();
    let hbmp = unsafe { CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) };

    if let Ok(bmp) = hbmp {
        if !bits_ptr.is_null() {
            let expected = (w * h * 4) as usize;
            if frame.bgra_premul.len() >= expected {
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        frame.bgra_premul.as_ptr(),
                        bits_ptr as *mut u8,
                        expected,
                    );
                }
            }
            let old = unsafe { SelectObject(mem_dc, bmp) };
            let pt_dst = POINT { x, y };
            let size = SIZE { cx: w, cy: h };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = unsafe {
                UpdateLayeredWindow(
                    hwnd,
                    screen_dc,
                    Some(&pt_dst),
                    Some(&size),
                    mem_dc,
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
            };
            unsafe {
                SelectObject(mem_dc, old);
            }
        }
        unsafe {
            let _ = DeleteObject(bmp);
        }
    }

    unsafe {
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
    }
}

/// # Safety
/// `hwnd` must be a valid window handle.
pub unsafe fn set_window_visible(hwnd: HWND, visible: bool) {
    unsafe {
        let _ = ShowWindow(hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
        if visible {
            reassert_topmost(hwnd);
        }
    }
}

/// # Safety
/// `hwnd` must be a valid window handle.
pub unsafe fn reassert_topmost(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
    }
}

thread_local! {
    static TOAST_TEXT: RefCell<String> = const { RefCell::new(String::new()) };
}

unsafe extern "system" fn toast_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let brush = unsafe { CreateSolidBrush(COLORREF(0x001E1916)) };
            unsafe {
                FillRect(hdc, &ps.rcPaint, brush);
                let _ = DeleteObject(brush);
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, COLORREF(0x00F2F2F2));
                let font = CreateFontW(
                    16,
                    0,
                    0,
                    0,
                    FW_SEMIBOLD.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.0 as u32,
                    OUT_DEFAULT_PRECIS.0 as u32,
                    CLIP_DEFAULT_PRECIS.0 as u32,
                    CLEARTYPE_QUALITY.0 as u32,
                    (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                    w!("Segoe UI"),
                );
                let old_font = SelectObject(hdc, font);
                let mut wide: Vec<u16> =
                    TOAST_TEXT.with(|cell| cell.borrow().encode_utf16().collect());
                if !wide.is_empty() {
                    let mut rc = ps.rcPaint;
                    DrawTextW(
                        hdc,
                        &mut wide,
                        &mut rc,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }
                SelectObject(hdc, old_font);
                let _ = DeleteObject(font);
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// # Safety
/// Must be called on the daemon UI thread.
pub unsafe fn create_toast_window() -> Option<HWND> {
    let hinstance = unsafe { GetModuleHandleW(None) }.ok()?;
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(toast_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: TOAST_CLASS_NAME,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&wc) };
    // WS_EX_LAYERED + WS_EX_TRANSPARENT is required for cross-process click-through on Windows
    let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let hwnd = unsafe {
        CreateWindowExW(
            ex,
            TOAST_CLASS_NAME,
            w!("DashX Toast"),
            WS_POPUP,
            0,
            0,
            260,
            34,
            None,
            None,
            hinstance,
            None,
        )
    }
    .ok()?;
    unsafe {
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 235, LWA_ALPHA);
    }
    Some(hwnd)
}

/// # Safety
/// `hwnd` must be a valid toast window created by `create_toast_window`.
pub unsafe fn show_toast(hwnd: HWND, monitor: &MonitorInfo, message: &str) {
    TOAST_TEXT.with(|cell| {
        *cell.borrow_mut() = message.to_string();
    });
    let w = ((message.chars().count() as i32 * 8) + 44).clamp(220, 440);
    let h = 34;
    let x = monitor.left + (monitor.width - w) / 2;
    let y = monitor.top + 28;
    unsafe {
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
        let _ = ShowWindow(hwnd, SW_SHOWNA);
        let _ = InvalidateRect(hwnd, None, true);
    }
}

/// # Safety
/// `hwnd` must be a valid toast window created by `create_toast_window`.
pub unsafe fn hide_toast(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}
