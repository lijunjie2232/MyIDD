use crate::config::ServerConfig;
use crate::idd_control;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplayDevicesW, EnumDisplaySettingsW, CDS_NORESET,
    CDS_SET_PRIMARY, CDS_UPDATEREGISTRY, DEVMODEW, DISPLAY_DEVICEW, DISPLAY_DEVICE_ACTIVE,
    DISPLAY_DEVICE_PRIMARY_DEVICE, DISP_CHANGE_SUCCESSFUL, DM_BITSPERPEL, DM_DISPLAYFREQUENCY,
    DM_PELSHEIGHT, DM_PELSWIDTH, DM_POSITION, ENUM_CURRENT_SETTINGS,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub device_name: String,
    pub adapter_name: String,
    pub is_primary: bool,
    pub is_virtual: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn str_to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn is_myidd_adapter(adapter_name: &str) -> bool {
    adapter_name.to_ascii_lowercase().contains("myidd")
}

fn is_virtual_adapter(adapter_name: &str) -> bool {
    let lower = adapter_name.to_ascii_lowercase();
    lower.contains("myidd")
        || lower.contains("idd")
        || lower.contains("virtual display")
        || lower.contains("parsec virtual")
}

fn find_preferred_virtual(monitors: &[MonitorInfo]) -> Option<&MonitorInfo> {
    monitors
        .iter()
        .find(|m| is_myidd_adapter(&m.adapter_name))
        .or_else(|| monitors.iter().find(|m| m.is_virtual))
}

/// Polls `enumerate_monitors()` until a MyIDD virtual display appears (or timeout elapses).
pub fn wait_for_virtual_monitor(max_wait_ms: u64) -> Vec<MonitorInfo> {
    let start = std::time::Instant::now();
    loop {
        let monitors = enumerate_monitors();
        if monitors.iter().any(|m| is_myidd_adapter(&m.adapter_name))
            || start.elapsed().as_millis() as u64 >= max_wait_ms
        {
            return monitors;
        }
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
}

pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut monitors = Vec::new();
    let mut idx: u32 = 0;

    unsafe {
        loop {
            let mut dd: DISPLAY_DEVICEW = std::mem::zeroed();
            dd.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(std::ptr::null(), idx, &mut dd, 0) == 0 {
                break;
            }
            idx += 1;

            if (dd.StateFlags & DISPLAY_DEVICE_ACTIVE) == 0 {
                continue;
            }

            let device_name = wide_to_string(&dd.DeviceName);
            let adapter_name = wide_to_string(&dd.DeviceString);
            let is_primary = (dd.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE) != 0;
            let is_virtual = is_virtual_adapter(&adapter_name);

            let mut dm: DEVMODEW = std::mem::zeroed();
            dm.dmSize = size_of::<DEVMODEW>() as u16;
            if EnumDisplaySettingsW(dd.DeviceName.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) != 0 {
                let pos = dm.Anonymous1.Anonymous2.dmPosition;
                monitors.push(MonitorInfo {
                    device_name,
                    adapter_name,
                    is_primary,
                    is_virtual,
                    x: pos.x,
                    y: pos.y,
                    width: dm.dmPelsWidth,
                    height: dm.dmPelsHeight,
                    refresh_hz: dm.dmDisplayFrequency,
                });
            }
        }
    }

    monitors
}

pub fn resolve_target_monitor(monitors: &[MonitorInfo], cfg: &ServerConfig) -> Option<MonitorInfo> {
    if monitors.is_empty() {
        return None;
    }

    let target = cfg.display.target_monitor.trim();
    if cfg.display.full_idd_control || target.eq_ignore_ascii_case("virtual") {
        if let Some(m) = find_preferred_virtual(monitors) {
            return Some(m.clone());
        }
    } else if target.eq_ignore_ascii_case("auto") || target.is_empty() {
        if let Some(m) = find_preferred_virtual(monitors) {
            return Some(m.clone());
        }
        if let Some(m) = monitors.iter().find(|m| m.is_primary) {
            return Some(m.clone());
        }
    } else if let Some(m) = monitors
        .iter()
        .find(|m| m.device_name.eq_ignore_ascii_case(target))
    {
        return Some(m.clone());
    }

    monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
        .cloned()
}

pub fn physical_monitor_count(monitors: &[MonitorInfo]) -> usize {
    monitors.iter().filter(|m| !m.is_virtual).count()
}

/// Determines whether the MyIDD virtual monitor should be plugged based on config & live hardware.
/// In default `auto_when_headless` mode, the IDD monitor is created ONLY when no physical monitor
/// is connected (`physical_count == 0`) and removed as soon as any physical monitor is connected.
pub fn should_plug_virtual(
    cfg: &ServerConfig,
    physical_count: usize,
    client_connected: bool,
) -> bool {
    if cfg.display.full_idd_control {
        return true;
    }
    match cfg.display.virtual_display_mode.as_str() {
        "always_on" => true,
        "on_connect" => client_connected,
        "disabled" => false,
        // "auto_when_headless" (default): strictly plug only when no physical monitor is attached
        _ => physical_count == 0,
    }
}

/// Stable fingerprint of the current active display list for detecting hotplug / topology changes.
pub fn monitor_topology_signature(monitors: &[MonitorInfo]) -> String {
    let mut parts: Vec<String> = monitors
        .iter()
        .map(|m| {
            format!(
                "{}|{}|{}|{}|{}x{}@{}@{},{}",
                m.device_name,
                m.adapter_name,
                m.is_primary as u8,
                m.is_virtual as u8,
                m.width,
                m.height,
                m.refresh_hz,
                m.x,
                m.y
            )
        })
        .collect();
    parts.sort();
    parts.join(";")
}

/// Ensures virtual display state matches `virtual_display_mode` (when `manage_plug_state` is true)
/// and applies multi-screen topology (`secondary` [default], `primary`, `only`, `mirror`)
/// and resolution/refresh rate.
pub fn apply_display_config(
    cfg: &ServerConfig,
    client_connected: bool,
    manage_plug_state: bool,
) -> Result<(), String> {
    crate::capture::attach_to_input_desktop();
    let mut monitors = enumerate_monitors();
    let physical_count = physical_monitor_count(&monitors);
    let (req_w, req_h) = cfg.parse_resolution().unwrap_or((1920, 1080));
    let req_hz = cfg.display.refresh_rate;

    // 1. Manage virtual IDD driver plug/unplug state if driver is installed
    let idd_status = idd_control::query_status();
    if idd_status.driver_connected && manage_plug_state {
        let should_plug = should_plug_virtual(cfg, physical_count, client_connected);

        if should_plug && !idd_status.plugged {
            let st = idd_control::plug_virtual_monitor(req_w, req_h, req_hz);
            if let Some(err) = st.message {
                return Err(format!("IDD plug failed: {}", err));
            }
            monitors = wait_for_virtual_monitor(1800);
        } else if should_plug
            && idd_status.plugged
            && (idd_status.width != req_w
                || idd_status.height != req_h
                || idd_status.refresh_hz != req_hz)
        {
            let st = idd_control::set_virtual_mode(req_w, req_h, req_hz);
            if let Some(err) = st.message {
                return Err(format!("IDD mode change failed: {}", err));
            }
            monitors = wait_for_virtual_monitor(1800);
        } else if !should_plug
            && idd_status.plugged
            && (physical_count > 0 || cfg.display.virtual_display_mode == "disabled")
        {
            let st = idd_control::unplug_virtual_monitor();
            if let Some(err) = st.message {
                return Err(format!("IDD unplug failed: {}", err));
            }
            std::thread::sleep(std::time::Duration::from_millis(450));
            monitors = enumerate_monitors();
        }
    }

    // 2. Apply resolution & multi-monitor topology for the target / virtual monitor
    let Some(target) = resolve_target_monitor(&monitors, cfg) else {
        return Ok(());
    };

    let target_w = cfg
        .parse_resolution()
        .map(|(w, _)| w)
        .unwrap_or(target.width);
    let target_h = cfg
        .parse_resolution()
        .map(|(_, h)| h)
        .unwrap_or(target.height);
    let effective_role = if cfg.display.full_idd_control {
        "only"
    } else {
        cfg.display.monitor_role.as_str()
    };

    // If there are multiple monitors and we have a virtual monitor, enforce its role
    if monitors.len() >= 2 {
        if let Some(virt) = find_preferred_virtual(&monitors).cloned() {
            if effective_role == "only" {
                // Make our virtual monitor primary and detach ALL other monitors
                stage_monitor_mode(&virt.device_name, 0, 0, target_w, target_h, req_hz, true)?;
                for other in &monitors {
                    if !other.device_name.eq_ignore_ascii_case(&virt.device_name) {
                        let _ = detach_monitor(&other.device_name);
                    }
                }
                return commit_display_changes();
            }

            if let Some(phys) = monitors
                .iter()
                .find(|m| !m.is_virtual)
                .or_else(|| {
                    monitors
                        .iter()
                        .find(|m| !m.device_name.eq_ignore_ascii_case(&virt.device_name))
                })
                .cloned()
            {
                match effective_role {
                    "primary" => {
                        // Make virtual monitor primary at (0,0), shift physical monitor to its right
                        stage_monitor_mode(
                            &virt.device_name,
                            0,
                            0,
                            target_w,
                            target_h,
                            req_hz,
                            true,
                        )?;
                        stage_monitor_mode(
                            &phys.device_name,
                            target_w as i32,
                            0,
                            phys.width,
                            phys.height,
                            phys.refresh_hz,
                            false,
                        )?;
                        return commit_display_changes();
                    }
                    "mirror" => {
                        // Overlap virtual monitor at (0,0) matching primary
                        stage_monitor_mode(
                            &phys.device_name,
                            0,
                            0,
                            phys.width,
                            phys.height,
                            phys.refresh_hz,
                            true,
                        )?;
                        stage_monitor_mode(
                            &virt.device_name,
                            0,
                            0,
                            target_w,
                            target_h,
                            req_hz,
                            false,
                        )?;
                        return commit_display_changes();
                    }
                    _ => {
                        // Default: "secondary" (sub screen!)
                        // Keep physical monitor as primary at (0,0) and place virtual monitor adjacent
                        let (vx, vy) = match cfg.display.monitor_position.as_str() {
                            "left" => (-(target_w as i32), 0),
                            "top" => (0, -(target_h as i32)),
                            "bottom" => (0, phys.height as i32),
                            _ => (phys.width as i32, 0), // "right" default
                        };
                        if !phys.is_primary || phys.x != 0 || phys.y != 0 {
                            stage_monitor_mode(
                                &phys.device_name,
                                0,
                                0,
                                phys.width,
                                phys.height,
                                phys.refresh_hz,
                                true,
                            )?;
                        }
                        stage_monitor_mode(
                            &virt.device_name,
                            vx,
                            vy,
                            target_w,
                            target_h,
                            req_hz,
                            false,
                        )?;
                        return commit_display_changes();
                    }
                }
            }
        }
    }

    // Single monitor or non-virtual target: only change resolution if explicitly requested & different
    if let Some((w, h)) = cfg.parse_resolution() {
        if target.width != w || target.height != h {
            stage_monitor_mode(
                &target.device_name,
                target.x,
                target.y,
                w,
                h,
                req_hz,
                target.is_primary,
            )?;
            return commit_display_changes();
        }
    }

    Ok(())
}

fn stage_monitor_mode(
    device_name: &str,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    hz: u32,
    set_primary: bool,
) -> Result<(), String> {
    let dev_wide = str_to_wide(device_name);
    unsafe {
        let mut dm: DEVMODEW = std::mem::zeroed();
        dm.dmSize = size_of::<DEVMODEW>() as u16;
        if EnumDisplaySettingsW(dev_wide.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) == 0 {
            return Err(format!("EnumDisplaySettingsW failed for {}", device_name));
        }

        // Skip redundant mode change if monitor is already at the exact target geometry & frequency
        let cur_pos = dm.Anonymous1.Anonymous2.dmPosition;
        if !set_primary
            && cur_pos.x == x
            && cur_pos.y == y
            && dm.dmPelsWidth == width
            && dm.dmPelsHeight == height
            && (hz == 0 || dm.dmDisplayFrequency == hz)
        {
            return Ok(());
        }

        dm.dmFields = DM_POSITION | DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL;
        if dm.dmBitsPerPel == 0 {
            dm.dmBitsPerPel = 32;
        }
        if hz > 0 {
            dm.dmFields |= DM_DISPLAYFREQUENCY;
            dm.dmDisplayFrequency = hz;
        }
        dm.Anonymous1.Anonymous2.dmPosition.x = x;
        dm.Anonymous1.Anonymous2.dmPosition.y = y;
        dm.dmPelsWidth = width;
        dm.dmPelsHeight = height;

        let mut flags = CDS_UPDATEREGISTRY | CDS_NORESET;
        if set_primary {
            flags |= CDS_SET_PRIMARY;
        }

        let mut res = ChangeDisplaySettingsExW(
            dev_wide.as_ptr(),
            &dm,
            std::ptr::null_mut(),
            flags,
            std::ptr::null(),
        );
        // Retry without forcing refresh rate if the adapter rejects the exact Hz value
        if res != DISP_CHANGE_SUCCESSFUL && (dm.dmFields & DM_DISPLAYFREQUENCY) != 0 {
            dm.dmFields &= !DM_DISPLAYFREQUENCY;
            res = ChangeDisplaySettingsExW(
                dev_wide.as_ptr(),
                &dm,
                std::ptr::null_mut(),
                flags,
                std::ptr::null(),
            );
        }
        // Fallback: try immediate dynamic change (no CDS_UPDATEREGISTRY / CDS_NORESET)
        if res != DISP_CHANGE_SUCCESSFUL {
            let dyn_flags = if set_primary { CDS_SET_PRIMARY } else { 0 };
            res = ChangeDisplaySettingsExW(
                dev_wide.as_ptr(),
                &dm,
                std::ptr::null_mut(),
                dyn_flags,
                std::ptr::null(),
            );
        }
        if res != DISP_CHANGE_SUCCESSFUL {
            return Err(format!(
                "ChangeDisplaySettingsExW failed for {} (code {})",
                device_name, res
            ));
        }
    }
    Ok(())
}

fn detach_monitor(device_name: &str) -> Result<(), String> {
    let dev_wide = str_to_wide(device_name);
    unsafe {
        let mut dm: DEVMODEW = std::mem::zeroed();
        dm.dmSize = size_of::<DEVMODEW>() as u16;
        dm.dmFields = DM_POSITION | DM_PELSWIDTH | DM_PELSHEIGHT;
        dm.dmPelsWidth = 0;
        dm.dmPelsHeight = 0;

        let res = ChangeDisplaySettingsExW(
            dev_wide.as_ptr(),
            &dm,
            std::ptr::null_mut(),
            CDS_UPDATEREGISTRY | CDS_NORESET,
            std::ptr::null(),
        );
        if res != DISP_CHANGE_SUCCESSFUL {
            return Err(format!(
                "Failed to detach monitor {} (code {})",
                device_name, res
            ));
        }
    }
    Ok(())
}

fn commit_display_changes() -> Result<(), String> {
    unsafe {
        let res = ChangeDisplaySettingsExW(
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        );
        if res != DISP_CHANGE_SUCCESSFUL {
            return Err(format!("Failed to commit display topology (code {})", res));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_monitors() -> Vec<MonitorInfo> {
        vec![
            MonitorInfo {
                device_name: r"\\.\DISPLAY1".into(),
                adapter_name: "NVIDIA RTX".into(),
                is_primary: true,
                is_virtual: false,
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                refresh_hz: 60,
            },
            MonitorInfo {
                device_name: r"\\.\DISPLAY2".into(),
                adapter_name: "MyIDD Virtual Display Adapter".into(),
                is_primary: false,
                is_virtual: true,
                x: 1920,
                y: 0,
                width: 1920,
                height: 1080,
                refresh_hz: 60,
            },
        ]
    }

    #[test]
    fn target_monitor_resolution() {
        let mons = sample_monitors();
        let mut cfg = ServerConfig::default();

        // "auto" prefers virtual monitor when present
        cfg.display.target_monitor = "auto".into();
        assert_eq!(
            resolve_target_monitor(&mons, &cfg).unwrap().device_name,
            r"\\.\DISPLAY2"
        );

        // explicit device name selects physical monitor
        cfg.display.target_monitor = r"\\.\DISPLAY1".into();
        assert_eq!(
            resolve_target_monitor(&mons, &cfg).unwrap().device_name,
            r"\\.\DISPLAY1"
        );

        // when no virtual monitor exists, "auto" falls back to primary
        let phys_only = vec![mons[0].clone()];
        cfg.display.target_monitor = "auto".into();
        assert_eq!(
            resolve_target_monitor(&phys_only, &cfg)
                .unwrap()
                .device_name,
            r"\\.\DISPLAY1"
        );
        assert!(resolve_target_monitor(&[], &cfg).is_none());
    }

    #[test]
    fn auto_when_headless_plug_policy() {
        let mut cfg = ServerConfig::default();
        assert_eq!(cfg.display.virtual_display_mode, "auto_when_headless");
        // Headless (0 physical) -> must plug IDD monitor
        assert!(should_plug_virtual(&cfg, 0, false));
        assert!(should_plug_virtual(&cfg, 0, true));
        // Any physical monitor connected -> must NOT keep IDD monitor plugged
        assert!(!should_plug_virtual(&cfg, 1, false));
        assert!(!should_plug_virtual(&cfg, 1, true));
        assert!(!should_plug_virtual(&cfg, 2, true));

        // Full IDD control overrides physical monitor presence
        cfg.display.full_idd_control = true;
        assert!(should_plug_virtual(&cfg, 1, false));
    }
}
