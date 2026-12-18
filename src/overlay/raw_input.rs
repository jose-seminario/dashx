use std::mem::size_of;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_MENU, VK_SHIFT, VK_XBUTTON1, VK_XBUTTON2,
};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RIDEV_INPUTSINK, RID_INPUT, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    RI_KEY_BREAK, RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_5_DOWN, RI_MOUSE_LEFT_BUTTON_DOWN,
    RI_MOUSE_LEFT_BUTTON_UP, RI_MOUSE_RIGHT_BUTTON_DOWN, RI_MOUSE_RIGHT_BUTTON_UP,
};

use crate::config::model::KeyBinding;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawEvent {
    LeftMouse(bool),
    RightMouse(bool),
    KeyOrSidePressed(u16),
}

pub struct RawInputTracker {
    held_keys: [bool; 256],
}

impl Default for RawInputTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl RawInputTracker {
    pub fn new() -> Self {
        Self {
            held_keys: [false; 256],
        }
    }

    pub unsafe fn register(hwnd: HWND) -> Result<(), String> {
        let devices = [
            RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x02, // Mouse
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            },
            RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x06, // Keyboard
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            },
        ];
        unsafe { RegisterRawInputDevices(&devices, size_of::<RAWINPUTDEVICE>() as u32) }
            .map_err(|e| format!("RegisterRawInputDevices: {e}"))
    }

    pub unsafe fn process_wm_input(&mut self, lparam: isize) -> Vec<RawEvent> {
        let mut out = Vec::new();
        let hraw = HRAWINPUT(lparam as *mut std::ffi::c_void);
        let mut size: u32 = 0;
        let header_size = size_of::<RAWINPUTHEADER>() as u32;
        if unsafe { GetRawInputData(hraw, RID_INPUT, None, &mut size, header_size) } != 0
            || size == 0
        {
            return out;
        }
        let mut buf = vec![0u8; size as usize];
        let written = unsafe {
            GetRawInputData(
                hraw,
                RID_INPUT,
                Some(buf.as_mut_ptr() as *mut std::ffi::c_void),
                &mut size,
                header_size,
            )
        };
        if written == u32::MAX || (written as usize) < size_of::<RAWINPUTHEADER>() {
            return out;
        }

        let raw = unsafe { &*(buf.as_ptr() as *const RAWINPUT) };
        if raw.header.dwType == RIM_TYPEMOUSE.0 {
            let flags = unsafe { raw.data.mouse.Anonymous.Anonymous.usButtonFlags } as u32;
            if (flags & RI_MOUSE_LEFT_BUTTON_DOWN) != 0 {
                out.push(RawEvent::LeftMouse(true));
            }
            if (flags & RI_MOUSE_LEFT_BUTTON_UP) != 0 {
                out.push(RawEvent::LeftMouse(false));
            }
            if (flags & RI_MOUSE_RIGHT_BUTTON_DOWN) != 0 {
                out.push(RawEvent::RightMouse(true));
            }
            if (flags & RI_MOUSE_RIGHT_BUTTON_UP) != 0 {
                out.push(RawEvent::RightMouse(false));
            }
            if (flags & RI_MOUSE_BUTTON_4_DOWN) != 0 {
                out.push(RawEvent::KeyOrSidePressed(VK_XBUTTON1.0));
            }
            if (flags & RI_MOUSE_BUTTON_5_DOWN) != 0 {
                out.push(RawEvent::KeyOrSidePressed(VK_XBUTTON2.0));
            }
        } else if raw.header.dwType == RIM_TYPEKEYBOARD.0 {
            let kb = unsafe { raw.data.keyboard };
            let vk = kb.VKey;
            if (vk as usize) < 256 {
                let is_break = (kb.Flags as u32 & RI_KEY_BREAK) != 0;
                if is_break {
                    self.held_keys[vk as usize] = false;
                } else if !self.held_keys[vk as usize] {
                    self.held_keys[vk as usize] = true;
                    out.push(RawEvent::KeyOrSidePressed(vk));
                }
            }
        }
        out
    }
}

pub fn binding_matches(binding: &KeyBinding, vk: u16) -> bool {
    if binding.vk_code != vk {
        return false;
    }
    let is_down = |vk_mod: i32| -> bool { unsafe { GetAsyncKeyState(vk_mod) < 0 } };
    let ctrl_ok = !binding.ctrl || is_down(VK_CONTROL.0 as i32);
    let alt_ok = !binding.alt || is_down(VK_MENU.0 as i32);
    let shift_ok = !binding.shift || is_down(VK_SHIFT.0 as i32);
    ctrl_ok && alt_ok && shift_ok
}
