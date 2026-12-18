use std::mem::size_of;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_MENU, VK_SHIFT, VK_XBUTTON1, VK_XBUTTON2,
};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RAWKEYBOARD, RAWMOUSE, RIDEV_INPUTSINK, RID_INPUT, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE,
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

    /// # Safety
    /// `hwnd` must be a valid window handle owned by the calling process.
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

    /// # Safety
    /// `lparam` must be the `HRAWINPUT` handle delivered by a `WM_INPUT` message.
    pub unsafe fn process_wm_input(&mut self, lparam: isize) -> Vec<RawEvent> {
        let hraw = HRAWINPUT(lparam as *mut std::ffi::c_void);
        let mut size: u32 = 0;
        let header_size = size_of::<RAWINPUTHEADER>() as u32;
        if unsafe { GetRawInputData(hraw, RID_INPUT, None, &mut size, header_size) } != 0
            || size == 0
        {
            return Vec::new();
        }

        let mut stack_buf = [0u64; 16]; // 128 bytes, 8-byte aligned
        let mut heap_buf = Vec::new();
        let bytes_mut: &mut [u8] = if (size as usize) <= 128 {
            let ptr = stack_buf.as_mut_ptr() as *mut u8;
            unsafe { std::slice::from_raw_parts_mut(ptr, size as usize) }
        } else {
            heap_buf.resize(size as usize, 0);
            &mut heap_buf
        };

        let written = unsafe {
            GetRawInputData(
                hraw,
                RID_INPUT,
                Some(bytes_mut.as_mut_ptr() as *mut std::ffi::c_void),
                &mut size,
                header_size,
            )
        };
        if written == u32::MAX {
            return Vec::new();
        }
        self.parse_raw_input_bytes(&bytes_mut[..written as usize])
    }

    pub fn parse_raw_input_bytes(&mut self, bytes: &[u8]) -> Vec<RawEvent> {
        let mut out = Vec::new();
        let hdr_sz = size_of::<RAWINPUTHEADER>();
        if bytes.len() < hdr_sz {
            return out;
        }

        let header = unsafe { std::ptr::read_unaligned(bytes.as_ptr() as *const RAWINPUTHEADER) };
        let payload = &bytes[hdr_sz..];

        if header.dwType == RIM_TYPEMOUSE.0 {
            if payload.len() < size_of::<RAWMOUSE>() {
                return out;
            }
            let mouse = unsafe { std::ptr::read_unaligned(payload.as_ptr() as *const RAWMOUSE) };
            let flags = unsafe { mouse.Anonymous.Anonymous.usButtonFlags } as u32;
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
        } else if header.dwType == RIM_TYPEKEYBOARD.0 {
            if payload.len() < size_of::<RAWKEYBOARD>() {
                return out;
            }
            let kb = unsafe { std::ptr::read_unaligned(payload.as_ptr() as *const RAWKEYBOARD) };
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

pub fn modifiers_match(binding: &KeyBinding, ctrl_down: bool, alt_down: bool, shift_down: bool) -> bool {
    binding.ctrl == ctrl_down && binding.alt == alt_down && binding.shift == shift_down
}

pub fn binding_matches(binding: &KeyBinding, vk: u16) -> bool {
    if binding.vk_code != vk {
        return false;
    }
    let is_down = |vk_mod: i32| -> bool { unsafe { GetAsyncKeyState(vk_mod) < 0 } };
    modifiers_match(
        binding,
        is_down(VK_CONTROL.0 as i32),
        is_down(VK_MENU.0 as i32),
        is_down(VK_SHIFT.0 as i32),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_40_byte_unaligned_keyboard_rawinput_without_ub() {
        let mut tracker = RawInputTracker::new();
        let hdr = RAWINPUTHEADER {
            dwType: RIM_TYPEKEYBOARD.0,
            dwSize: (size_of::<RAWINPUTHEADER>() + size_of::<RAWKEYBOARD>()) as u32,
            ..Default::default()
        };
        let kb = RAWKEYBOARD {
            VKey: 0x75, // F6
            Flags: 0,   // key down
            ..Default::default()
        };

        // Intentionally offset by 1 byte to verify unaligned safety
        let mut buf = vec![0xAAu8];
        let hdr_bytes = unsafe {
            std::slice::from_raw_parts(&hdr as *const _ as *const u8, size_of::<RAWINPUTHEADER>())
        };
        let kb_bytes = unsafe {
            std::slice::from_raw_parts(&kb as *const _ as *const u8, size_of::<RAWKEYBOARD>())
        };
        buf.extend_from_slice(hdr_bytes);
        buf.extend_from_slice(kb_bytes);

        assert_eq!(buf.len() - 1, 40);
        let evs = tracker.parse_raw_input_bytes(&buf[1..]);
        assert_eq!(evs, vec![RawEvent::KeyOrSidePressed(0x75)]);

        // Auto-repeat while held does not re-trigger until break
        assert!(tracker.parse_raw_input_bytes(&buf[1..]).is_empty());
    }

    #[test]
    fn binding_requires_exact_modifier_match() {
        let f6 = KeyBinding::default();
        assert!(modifiers_match(&f6, false, false, false));
        assert!(!modifiers_match(&f6, true, false, false));
        assert!(!modifiers_match(&f6, false, true, false));
    }
}
