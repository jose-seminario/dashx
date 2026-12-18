use std::mem::size_of;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject, HBITMAP};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    PostMessageW, SetForegroundWindow, TrackPopupMenu, HICON, ICONINFO, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, TPM_BOTTOMALIGN, TPM_LEFTALIGN, WM_NULL,
};

pub const WM_APP_TRAY: u32 = 0x8000 + 3;
pub const CMD_OPEN_EDITOR: usize = 1001;
pub const CMD_TOGGLE_ACTIVE: usize = 1002;
pub const CMD_TOGGLE_AUTOSTART: usize = 1003;
pub const CMD_EXIT: usize = 1004;

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
}

unsafe fn build_crosshair_hicon() -> HICON {
    // 16x16 RGBA pixel buffer (mint-green delicate cross + dark outline)
    let mut bgra = [0u8; 16 * 16 * 4];
    let mut set_px = |x: usize, y: usize, r: u8, g: u8, b: u8, a: u8| {
        if x < 16 && y < 16 {
            let i = (y * 16 + x) * 4;
            bgra[i] = b;
            bgra[i + 1] = g;
            bgra[i + 2] = r;
            bgra[i + 3] = a;
        }
    };
    for i in 2..14 {
        if !(6..=9).contains(&i) {
            set_px(7, i, 0, 255, 170, 255);
            set_px(8, i, 0, 255, 170, 255);
            set_px(i, 7, 0, 255, 170, 255);
            set_px(i, 8, 0, 255, 170, 255);
        }
    }
    set_px(7, 7, 255, 255, 255, 255);
    set_px(8, 7, 255, 255, 255, 255);
    set_px(7, 8, 255, 255, 255, 255);
    set_px(8, 8, 255, 255, 255, 255);

    let hbm_color: HBITMAP = unsafe {
        CreateBitmap(16, 16, 1, 32, Some(bgra.as_ptr() as *const std::ffi::c_void))
    };
    let mask = [0u8; 16 * 2];
    let hbm_mask: HBITMAP = unsafe {
        CreateBitmap(16, 16, 1, 1, Some(mask.as_ptr() as *const std::ffi::c_void))
    };

    let info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    let hicon = unsafe { CreateIconIndirect(&info) }.unwrap_or_default();
    unsafe {
        let _ = DeleteObject(hbm_color);
        let _ = DeleteObject(hbm_mask);
    }
    hicon
}

impl TrayIcon {
    /// # Safety
    /// `hwnd` must be a valid window handle owned by the calling thread.
    pub unsafe fn create(hwnd: HWND) -> Self {
        let hicon = unsafe { build_crosshair_hicon() };
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: hicon,
            ..Default::default()
        };
        let tip: Vec<u16> = "DashX — Overlay de Mira".encode_utf16().collect();
        let copy_len = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
        Self { hwnd, hicon }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// # Safety
    /// Must be called on the tray window's thread with no active `RefCell` borrows.
    pub unsafe fn show_context_menu_for(hwnd: HWND, is_active: bool, autostart: bool) {
        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };
        unsafe {
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_OPEN_EDITOR, w!("Abrir Editor DashX"));
            let _ = AppendMenuW(
                hmenu,
                MF_STRING | if is_active { MF_CHECKED } else { MF_UNCHECKED },
                CMD_TOGGLE_ACTIVE,
                w!("Mira Activa"),
            );
            let _ = AppendMenuW(
                hmenu,
                MF_STRING | if autostart { MF_CHECKED } else { MF_UNCHECKED },
                CMD_TOGGLE_AUTOSTART,
                w!("Iniciar con Windows"),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_EXIT, w!("Salir"));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(hwnd);
            let _ = TrackPopupMenu(
                hmenu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                0,
                hwnd,
                None,
            );
            let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(hmenu);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            if !self.hicon.is_invalid() {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}
