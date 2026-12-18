pub mod game_watch;
pub mod raw_input;
pub mod state;
pub mod tray;
pub mod win32_window;

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Instant;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DispatchMessageW, FindWindowW, GetMessageW, KillTimer, PostQuitMessage,
    SetForegroundWindow, SetTimer, ShowWindow, TranslateMessage, MSG, SW_RESTORE, WM_COMMAND,
    WM_DESTROY, WM_DISPLAYCHANGE, WM_INPUT, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP,
    WM_TIMER,
};

use crate::config::model::CrosshairShape;
use crate::config::persistence::{
    config_file_path, load_config_from, save_config_atomic, set_autostart_enabled,
};
use crate::ipc::pipe::{pipe_name_for_pid, IpcMessage, PipeServer, WM_APP_IPC};
use crate::overlay::game_watch::{foreground_exe_name, GameWatchHook, WM_APP_FOREGROUND};
use crate::overlay::raw_input::{binding_matches, RawEvent, RawInputTracker};
use crate::overlay::state::DaemonState;
use crate::overlay::tray::{
    TrayIcon, CMD_EXIT, CMD_OPEN_EDITOR, CMD_TOGGLE_ACTIVE, CMD_TOGGLE_AUTOSTART, WM_APP_TRAY,
};
use crate::overlay::win32_window::{
    create_overlay_window, create_toast_window, enumerate_monitors, hide_toast, reassert_topmost,
    resolve_monitor, set_window_visible, show_toast, update_layered_frame, MonitorInfo,
};
use crate::renderer::assets::LoadedAsset;
use crate::renderer::skia::render_crosshair_bgra;

pub const WM_APP_OPEN_EDITOR: u32 = 0x8000 + 4;

const TIMER_BLOOM: usize = 1;
const TIMER_ZORDER: usize = 2;
const TIMER_TOAST: usize = 3;

struct CachedAsset {
    path: String,
    asset: Option<LoadedAsset>,
}

struct DaemonRuntime {
    hwnd: HWND,
    toast_hwnd: Option<HWND>,
    state: DaemonState,
    monitors: Vec<MonitorInfo>,
    raw_input: RawInputTracker,
    pipe: PipeServer,
    tray: TrayIcon,
    _game_hook: Option<GameWatchHook>,
    cached_asset: CachedAsset,
    bloom_timer_active: bool,
    last_tick: Instant,
    editor_child: Option<Child>,
    was_visible: bool,
}

thread_local! {
    static RUNTIME: RefCell<Option<DaemonRuntime>> = const { RefCell::new(None) };
}

impl DaemonRuntime {
    fn current_asset(&mut self) -> Option<&LoadedAsset> {
        let shape = self.state.active_profile().hipfire.shape;
        let path = self.state.active_profile().hipfire.asset.path.clone();
        if shape != CrosshairShape::CustomAsset || path.is_empty() {
            return None;
        }
        if self.cached_asset.path != path {
            self.cached_asset.path = path.clone();
            self.cached_asset.asset = LoadedAsset::from_path(&PathBuf::from(&path)).ok();
        }
        self.cached_asset.asset.as_ref()
    }

    fn current_monitor(&self) -> MonitorInfo {
        let mon_id = self
            .state
            .active_profile()
            .hipfire
            .placement
            .monitor_id
            .as_deref();
        resolve_monitor(&self.monitors, mon_id).clone()
    }

    fn render_and_apply(&mut self) {
        let visible = self.state.is_visible();
        if !visible {
            if self.was_visible {
                self.was_visible = false;
                unsafe {
                    set_window_visible(self.hwnd, false);
                }
            }
            self.sync_bloom_timer();
            return;
        }

        let profile = self.state.active_profile().clone();
        let rstate = self.state.render_state();
        let monitor = self.current_monitor();
        let offset_x = profile.hipfire.placement.offset_x;
        let offset_y = profile.hipfire.placement.offset_y;
        let asset = self.current_asset();
        let frame = render_crosshair_bgra(&profile, rstate, asset);
        unsafe {
            // Paint layered buffer before revealing window so there is never an uninitialized flash
            update_layered_frame(self.hwnd, &frame, &monitor, offset_x, offset_y);
            if !self.was_visible {
                self.was_visible = true;
                set_window_visible(self.hwnd, true);
            }
        }
        self.sync_bloom_timer();
    }

    fn sync_bloom_timer(&mut self) {
        let need = self.state.needs_animation();
        if need && !self.bloom_timer_active {
            self.last_tick = Instant::now();
            unsafe {
                let _ = SetTimer(self.hwnd, TIMER_BLOOM, 8, None);
            }
            self.bloom_timer_active = true;
        } else if !need && self.bloom_timer_active {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_BLOOM);
            }
            self.bloom_timer_active = false;
        }
    }

    fn trigger_toast(&self, text: &str) {
        if !self.state.config.show_osd_toast {
            return;
        }
        if let Some(th) = self.toast_hwnd {
            let mon = self.current_monitor();
            unsafe {
                show_toast(th, &mon, text);
                let _ = SetTimer(self.hwnd, TIMER_TOAST, 1100, None);
            }
        }
    }

    fn open_editor(&mut self) {
        if let Some(ref mut child) = self.editor_child
            && let Ok(None) = child.try_wait()
        {
            if let Ok(ed_hwnd) = unsafe { FindWindowW(None, w!("DashX")) } {
                unsafe {
                    let _ = ShowWindow(ed_hwnd, SW_RESTORE);
                    let _ = SetForegroundWindow(ed_hwnd);
                }
            }
            return;
        }
        if let Ok(exe) = std::env::current_exe()
            && let Ok(child) = Command::new(exe)
                .args(["--editor", "--pipe", &self.pipe.pipe_name])
                .spawn()
        {
            self.editor_child = Some(child);
        }
    }

    fn cycle_profile(&mut self) {
        let len = self.state.config.profiles.len();
        if len <= 1 {
            return;
        }
        let cur = self
            .state
            .config
            .profiles
            .iter()
            .position(|p| p.id == self.state.config.active_profile_id)
            .unwrap_or(0);
        let next = (cur + 1) % len;
        let next_id = self.state.config.profiles[next].id.clone();
        let next_name = self.state.config.profiles[next].name.clone();
        self.state.config.active_profile_id = next_id;
        self.state.matched_game_profile_id = None;
        let _ = save_config_atomic(&config_file_path(), &self.state.config);
        self.trigger_toast(&format!("Perfil: {next_name}"));
        self.render_and_apply();
    }
}

unsafe extern "system" fn daemon_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_INPUT => {
            RUNTIME.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let Some(rt) = borrow.as_mut() else {
                    return;
                };
                let events = unsafe { rt.raw_input.process_wm_input(lparam.0) };
                let mut dirty = false;
                for ev in events {
                    match ev {
                        RawEvent::LeftMouse(down) => {
                            let prev_fire = rt.state.is_firing;
                            let prev_bloom = rt.state.bloom_px;
                            rt.state.on_left_mouse(down);
                            if rt.state.is_firing != prev_fire
                                || (rt.state.bloom_px - prev_bloom).abs() > 0.01
                            {
                                dirty = true;
                            }
                        }
                        RawEvent::RightMouse(down) => {
                            let prev_ads = rt.state.is_ads;
                            rt.state.on_right_mouse(down);
                            if rt.state.is_ads != prev_ads {
                                dirty = true;
                            }
                        }
                        RawEvent::KeyOrSidePressed(vk) => {
                            if rt.state.editor_focused {
                                continue;
                            }
                            if let Some(ref bind) = rt.state.config.activation_hotkey
                                && binding_matches(bind, vk)
                            {
                                let active = rt.state.toggle_activation();
                                rt.trigger_toast(if active {
                                    "DashX: Mira Activa"
                                } else {
                                    "DashX: Standby"
                                });
                                dirty = true;
                            }
                            if let Some(ref bind) = rt.state.config.cycle_profile_hotkey
                                && binding_matches(bind, vk)
                            {
                                rt.cycle_profile();
                                dirty = false;
                            }
                        }
                    }
                }
                if dirty {
                    rt.render_and_apply();
                }
            });
            LRESULT(0)
        }
        WM_APP_IPC => {
            RUNTIME.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let Some(rt) = borrow.as_mut() else {
                    return;
                };
                while let Some(ipc_msg) = rt.pipe.try_recv() {
                    match ipc_msg {
                        IpcMessage::PreviewProfile(p) => {
                            rt.cached_asset.path.clear();
                            rt.state.preview_override = Some(p);
                            rt.state.force_visible_for_editor = true;
                            rt.render_and_apply();
                        }
                        IpcMessage::CommitConfig(cfg) => {
                            rt.cached_asset.path.clear();
                            rt.state.config = cfg;
                            rt.state.preview_override = None;
                            let _ = save_config_atomic(&config_file_path(), &rt.state.config);
                            if let Ok(exe) = std::env::current_exe() {
                                let _ = set_autostart_enabled(rt.state.config.start_with_windows, &exe);
                            }
                            rt.render_and_apply();
                        }
                        IpcMessage::SetForceVisible(v) => {
                            rt.state.force_visible_for_editor = v;
                            rt.render_and_apply();
                        }
                        IpcMessage::EditorFocused(f) => {
                            rt.state.editor_focused = f;
                        }
                        IpcMessage::CloseEditor => {
                            rt.state.preview_override = None;
                            rt.state.force_visible_for_editor = false;
                            rt.state.editor_focused = false;
                            rt.render_and_apply();
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_FOREGROUND => {
            RUNTIME.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let Some(rt) = borrow.as_mut() else {
                    return;
                };
                let fg_hwnd = HWND(wparam.0 as *mut std::ffi::c_void);
                let exe = foreground_exe_name(Some(fg_hwnd));
                let was_visible = rt.state.is_visible();
                let changed = rt.state.on_foreground_exe(exe.as_deref());
                if changed {
                    if !was_visible && rt.state.is_visible() {
                        let name = rt.state.active_profile().name.clone();
                        rt.trigger_toast(&format!("DashX: {name}"));
                    }
                    rt.render_and_apply();
                } else if rt.state.is_visible() {
                    unsafe {
                        reassert_topmost(rt.hwnd);
                    }
                }
                if rt.state.is_visible() {
                    unsafe {
                        let _ = SetTimer(rt.hwnd, TIMER_ZORDER, 250, None);
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_OPEN_EDITOR => {
            RUNTIME.with(|cell| {
                if let Some(rt) = cell.borrow_mut().as_mut() {
                    rt.open_editor();
                }
            });
            LRESULT(0)
        }
        WM_APP_TRAY => {
            let ev = lparam.0 as u32;
            if ev == WM_RBUTTONUP {
                // Copy state & tray hwnd out before TrackPopupMenu's modal loop to avoid RefCell re-entrancy panic
                let snapshot = RUNTIME.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .map(|rt| (rt.tray.hwnd(), rt.state.is_visible(), rt.state.config.start_with_windows))
                });
                if let Some((tray_hwnd, is_vis, autostart)) = snapshot {
                    unsafe {
                        TrayIcon::show_context_menu_for(tray_hwnd, is_vis, autostart);
                    }
                }
            } else if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                RUNTIME.with(|cell| {
                    if let Some(rt) = cell.borrow_mut().as_mut() {
                        rt.open_editor();
                    }
                });
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = wparam.0 & 0xFFFF;
            match cmd {
                CMD_OPEN_EDITOR => {
                    RUNTIME.with(|cell| {
                        if let Some(rt) = cell.borrow_mut().as_mut() {
                            rt.open_editor();
                        }
                    });
                }
                CMD_TOGGLE_ACTIVE => {
                    RUNTIME.with(|cell| {
                        if let Some(rt) = cell.borrow_mut().as_mut() {
                            let active = rt.state.toggle_activation();
                            rt.trigger_toast(if active {
                                "DashX: Mira Activa"
                            } else {
                                "DashX: Standby"
                            });
                            rt.render_and_apply();
                        }
                    });
                }
                CMD_TOGGLE_AUTOSTART => {
                    RUNTIME.with(|cell| {
                        if let Some(rt) = cell.borrow_mut().as_mut() {
                            let next = !rt.state.config.start_with_windows;
                            if let Ok(exe) = std::env::current_exe()
                                && set_autostart_enabled(next, &exe).is_ok()
                            {
                                rt.state.config.start_with_windows = next;
                                let _ = save_config_atomic(&config_file_path(), &rt.state.config);
                            }
                        }
                    });
                }
                CMD_EXIT => {
                    RUNTIME.with(|cell| {
                        if let Some(rt) = cell.borrow_mut().as_mut()
                            && let Some(ref mut child) = rt.editor_child
                        {
                            let _ = child.kill();
                        }
                    });
                    unsafe { PostQuitMessage(0) };
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let id = wparam.0;
            RUNTIME.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let Some(rt) = borrow.as_mut() else {
                    return;
                };
                match id {
                    TIMER_BLOOM => {
                        let now = Instant::now();
                        let dt = (now - rt.last_tick).as_secs_f32().clamp(0.001, 0.05);
                        rt.last_tick = now;
                        if rt.state.tick_bloom(dt) || !rt.state.needs_animation() {
                            rt.render_and_apply();
                        }
                    }
                    TIMER_ZORDER => unsafe {
                        let _ = KillTimer(rt.hwnd, TIMER_ZORDER);
                        if rt.state.is_visible() {
                            reassert_topmost(rt.hwnd);
                        }
                    },
                    TIMER_TOAST => unsafe {
                        let _ = KillTimer(rt.hwnd, TIMER_TOAST);
                        if let Some(th) = rt.toast_hwnd {
                            hide_toast(th);
                        }
                    },
                    _ => {}
                }
            });
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            RUNTIME.with(|cell| {
                if let Some(rt) = cell.borrow_mut().as_mut() {
                    rt.monitors = enumerate_monitors();
                    rt.render_and_apply();
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub fn run_daemon(open_editor_on_start: bool) -> Result<(), String> {
    let config = load_config_from(&config_file_path());
    let state = DaemonState::new(config);
    let monitors = enumerate_monitors();
    let hwnd = unsafe { create_overlay_window(daemon_wnd_proc) }?;
    let toast_hwnd = unsafe { create_toast_window() };

    let raw_input = RawInputTracker::new();
    unsafe { RawInputTracker::register(hwnd) }?;

    let pid = std::process::id();
    let pipe = PipeServer::start(pipe_name_for_pid(pid), hwnd.0 as isize);
    let tray = unsafe { TrayIcon::create(hwnd) };
    let game_hook = unsafe { GameWatchHook::install(hwnd) };

    let mut rt = DaemonRuntime {
        hwnd,
        toast_hwnd,
        state,
        monitors,
        raw_input,
        pipe,
        tray,
        _game_hook: game_hook,
        cached_asset: CachedAsset {
            path: String::new(),
            asset: None,
        },
        bloom_timer_active: false,
        last_tick: Instant::now(),
        editor_child: None,
        was_visible: false,
    };

    if let Some(exe) = foreground_exe_name(None) {
        rt.state.on_foreground_exe(Some(&exe));
    }
    rt.render_and_apply();

    if open_editor_on_start {
        rt.open_editor();
    }

    RUNTIME.with(|cell| {
        *cell.borrow_mut() = Some(rt);
    });

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    RUNTIME.with(|cell| {
        *cell.borrow_mut() = None;
    });

    Ok(())
}
