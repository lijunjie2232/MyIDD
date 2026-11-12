use crate::capture;
use crate::display::MonitorInfo;
use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Foundation::{FreeLibrary, GetLastError};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN,
    MOUSEEVENTF_XUP, MOUSEINPUT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

pub const MOUSE_MOVE: u8 = 0;
pub const MOUSE_DOWN: u8 = 1;
pub const MOUSE_UP: u8 = 2;
pub const MOUSE_WHEEL_V: u8 = 3;
pub const MOUSE_WHEEL_H: u8 = 4;

pub const BTN_LEFT: u8 = 1;
pub const BTN_RIGHT: u8 = 2;
pub const BTN_MIDDLE: u8 = 3;
pub const BTN_X1: u8 = 4;
pub const BTN_X2: u8 = 5;

pub fn compute_virtual_desk_coords(
    x_norm: f32,
    y_norm: f32,
    monitor: &MonitorInfo,
    vx: i32,
    vy: i32,
    vw: i32,
    vh: i32,
) -> (i32, i32) {
    let x_clamped = x_norm.clamp(0.0, 1.0);
    let y_clamped = y_norm.clamp(0.0, 1.0);
    let vw = vw.max(1);
    let vh = vh.max(1);

    let target_px =
        monitor.x as f64 + (x_clamped as f64) * (monitor.width.saturating_sub(1) as f64);
    let target_py =
        monitor.y as f64 + (y_clamped as f64) * (monitor.height.saturating_sub(1) as f64);

    let abs_x = (((target_px - vx as f64) * 65535.0) / (vw.saturating_sub(1).max(1) as f64))
        .round()
        .clamp(0.0, 65535.0) as i32;
    let abs_y = (((target_py - vy as f64) * 65535.0) / (vh.saturating_sub(1).max(1) as f64))
        .round()
        .clamp(0.0, 65535.0) as i32;
    (abs_x, abs_y)
}

pub fn inject_mouse(
    action: u8,
    button: u8,
    x_norm: f32,
    y_norm: f32,
    delta: i32,
    monitor: &MonitorInfo,
) {
    capture::attach_to_input_desktop();
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);

        let (abs_x, abs_y) = compute_virtual_desk_coords(x_norm, y_norm, monitor, vx, vy, vw, vh);

        let mut flags = MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_MOVE;
        let mut mouse_data: u32 = 0;

        match action {
            MOUSE_MOVE => {}
            MOUSE_DOWN => match button {
                BTN_LEFT => flags |= MOUSEEVENTF_LEFTDOWN,
                BTN_RIGHT => flags |= MOUSEEVENTF_RIGHTDOWN,
                BTN_MIDDLE => flags |= MOUSEEVENTF_MIDDLEDOWN,
                BTN_X1 => {
                    flags |= MOUSEEVENTF_XDOWN;
                    mouse_data = 1;
                }
                BTN_X2 => {
                    flags |= MOUSEEVENTF_XDOWN;
                    mouse_data = 2;
                }
                _ => {}
            },
            MOUSE_UP => match button {
                BTN_LEFT => flags |= MOUSEEVENTF_LEFTUP,
                BTN_RIGHT => flags |= MOUSEEVENTF_RIGHTUP,
                BTN_MIDDLE => flags |= MOUSEEVENTF_MIDDLEUP,
                BTN_X1 => {
                    flags |= MOUSEEVENTF_XUP;
                    mouse_data = 1;
                }
                BTN_X2 => {
                    flags |= MOUSEEVENTF_XUP;
                    mouse_data = 2;
                }
                _ => {}
            },
            MOUSE_WHEEL_V => {
                flags |= MOUSEEVENTF_WHEEL;
                mouse_data = delta as u32;
            }
            MOUSE_WHEEL_H => {
                flags |= MOUSEEVENTF_HWHEEL;
                mouse_data = delta as u32;
            }
            _ => return,
        }

        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: abs_x,
                    dy: abs_y,
                    mouseData: mouse_data,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        SendInput(1, &input, size_of::<INPUT>() as i32);
    }
}

pub fn inject_key(is_down: bool, vk: u16, scan: u16, flags: u8) {
    capture::attach_to_input_desktop();
    unsafe {
        let mut dw_flags = 0u32;
        if !is_down {
            dw_flags |= KEYEVENTF_KEYUP;
        }
        if (flags & 0x01) != 0 || is_extended_vk(vk) {
            dw_flags |= KEYEVENTF_EXTENDEDKEY;
        }

        let sc = if scan != 0 {
            scan
        } else {
            MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16
        };

        // Use VK when available; fall back to scancode-only if vk == 0
        if vk == 0 && sc != 0 {
            dw_flags |= KEYEVENTF_SCANCODE;
        }

        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: sc,
                    dwFlags: dw_flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let sent = SendInput(1, &input, size_of::<INPUT>() as i32);
        if sent == 0 {
            eprintln!(
                "[input] SendInput(keyboard vk=0x{:02X} scan=0x{:02X}) failed (err={}). \
                 Note: if targeting an elevated/Admin window, run myidd-server as Administrator or Windows Service.",
                vk,
                sc,
                GetLastError()
            );
        }
    }
}

/// Triggers the Windows Secure Attention Sequence (Ctrl+Alt+Del) via `sas.dll!SendSAS`.
/// Works when running as LocalSystem (Windows Service Agent) to wake/unlock the login screen.
pub fn send_ctrl_alt_del() -> Result<(), String> {
    let dll_name: Vec<u16> = OsStr::new("sas.dll").encode_wide().chain(Some(0)).collect();
    unsafe {
        let hmod = LoadLibraryW(dll_name.as_ptr());
        if hmod.is_null() {
            return Err("Failed to load sas.dll".into());
        }
        let proc = GetProcAddress(hmod, b"SendSAS\0".as_ptr());
        if let Some(f) = proc {
            let send_sas: unsafe extern "system" fn(i32) = std::mem::transmute(f);
            send_sas(0); // AsUser = FALSE (service / SYSTEM)
            FreeLibrary(hmod);
            Ok(())
        } else {
            FreeLibrary(hmod);
            Err("SendSAS entry point not found in sas.dll".into())
        }
    }
}

fn is_extended_vk(vk: u16) -> bool {
    matches!(
        vk,
        0x21..=0x28 // PageUp, PageDown, End, Home, Arrows
        | 0x2D..=0x2E // Insert, Delete
        | 0x5B..=0x5D // LWin, RWin, Apps
        | 0xA3 // RControl
        | 0xA5 // RMenu (Right Alt)
        | 0x6F // Divide
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_monitor_virtual_desk_mapping() {
        // Primary 1920x1080 at (0,0), Virtual sub-screen 1920x1080 at (1920,0) -> virtual desktop 3840x1080
        let sub_right = MonitorInfo {
            device_name: r"\\.\DISPLAY2".into(),
            adapter_name: "MyIDD".into(),
            is_primary: false,
            is_virtual: true,
            x: 1920,
            y: 0,
            width: 1920,
            height: 1080,
            refresh_hz: 60,
        };
        let (x0, y0) = compute_virtual_desk_coords(0.0, 0.0, &sub_right, 0, 0, 3840, 1080);
        let (x1, y1) = compute_virtual_desk_coords(1.0, 1.0, &sub_right, 0, 0, 3840, 1080);
        assert!((x0 - 32776).abs() <= 20, "x0={}", x0);
        assert_eq!(y0, 0);
        assert_eq!(x1, 65535);
        assert_eq!(y1, 65535);

        // Virtual sub-screen to the LEFT of primary at (-1920, 0) -> virtual desktop vx=-1920, vw=3840
        let sub_left = MonitorInfo {
            x: -1920,
            ..sub_right
        };
        let (lx0, _) = compute_virtual_desk_coords(0.0, 0.5, &sub_left, -1920, 0, 3840, 1080);
        let (lx1, ly1) = compute_virtual_desk_coords(1.0, 0.5, &sub_left, -1920, 0, 3840, 1080);
        assert_eq!(lx0, 0);
        assert!((lx1 - 32759).abs() <= 20, "lx1={}", lx1);
        assert!((ly1 - 32767).abs() <= 40, "ly1={}", ly1);
    }
}
