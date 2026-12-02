use crate::config::ServerConfig;
use crate::idd_control;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Devices::Display::{
    SetDisplayConfig, SDC_APPLY, SDC_TOPOLOGY_EXTEND, SDC_TOPOLOGY_EXTERNAL, SDC_TOPOLOGY_INTERNAL,
};
use windows_sys::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplayDevicesW, EnumDisplaySettingsW, CDS_NORESET,
    CDS_SET_PRIMARY, CDS_UPDATEREGISTRY, DEVMODEW, DISPLAY_DEVICEW, DISPLAY_DEVICE_ACTIVE,
    DISPLAY_DEVICE_MIRRORING_DRIVER, DISPLAY_DEVICE_PRIMARY_DEVICE, DISP_CHANGE_SUCCESSFUL,
    DM_BITSPERPEL, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH, DM_POSITION,
    ENUM_CURRENT_SETTINGS, ENUM_REGISTRY_SETTINGS,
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

pub fn is_myidd_adapter(adapter_name: &str) -> bool {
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

/// Polls `enumerate_monitors()` until the MyIDD virtual display is gone (or timeout elapses).
pub fn wait_for_virtual_unplug(max_wait_ms: u64) -> Vec<MonitorInfo> {
    let start = std::time::Instant::now();
    loop {
        let monitors = enumerate_monitors();
        if !monitors.iter().any(|m| is_myidd_adapter(&m.adapter_name))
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
    // SAFETY: Never detach physical monitors ("only" / full_idd_control) when no remote client
    // is connected — otherwise the host's local monitor goes black at startup or after disconnect,
    // leaving the user unable to see or close the server.
    let requested_only = cfg.display.full_idd_control || cfg.display.monitor_role == "only";
    let effective_role = if requested_only {
        if client_connected {
            "only"
        } else {
            "secondary"
        }
    } else {
        cfg.display.monitor_role.as_str()
    };

    // If not in active exclusive virtual-only mode, recover any previously detached physical monitors
    if effective_role != "only" && recover_detached_physical_monitors(false) > 0 {
        monitors = enumerate_monitors();
    }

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

/// Finds a reasonable display mode for a detached physical monitor (registry mode first,
/// otherwise the highest-resolution 32-bpp mode preferring 60 Hz).
unsafe fn find_restore_mode(device_name: &[u16]) -> Option<DEVMODEW> {
    let mut dm: DEVMODEW = std::mem::zeroed();
    dm.dmSize = size_of::<DEVMODEW>() as u16;
    if EnumDisplaySettingsW(device_name.as_ptr(), ENUM_REGISTRY_SETTINGS, &mut dm) != 0
        && dm.dmPelsWidth >= 640
        && dm.dmPelsHeight >= 480
    {
        return Some(dm);
    }

    let mut best: Option<DEVMODEW> = None;
    let mut mode_idx: u32 = 0;
    loop {
        let mut cand: DEVMODEW = std::mem::zeroed();
        cand.dmSize = size_of::<DEVMODEW>() as u16;
        if EnumDisplaySettingsW(device_name.as_ptr(), mode_idx, &mut cand) == 0 {
            break;
        }
        mode_idx += 1;
        if cand.dmPelsWidth < 640 || cand.dmPelsHeight < 480 {
            continue;
        }
        let take = match best {
            None => true,
            Some(ref cur) => {
                let cand_area = (cand.dmPelsWidth as u64) * (cand.dmPelsHeight as u64);
                let cur_area = (cur.dmPelsWidth as u64) * (cur.dmPelsHeight as u64);
                if cand_area != cur_area {
                    cand_area > cur_area
                } else if cand.dmBitsPerPel != cur.dmBitsPerPel {
                    cand.dmBitsPerPel > cur.dmBitsPerPel
                } else if cand.dmDisplayFrequency == 60 && cur.dmDisplayFrequency != 60 {
                    true
                } else {
                    cand.dmDisplayFrequency > cur.dmDisplayFrequency && cur.dmDisplayFrequency != 60
                }
            }
        };
        if take {
            best = Some(cand);
        }
    }
    best
}

/// Re-attaches any connected physical monitors that were previously detached ("banned")
/// via `ChangeDisplaySettingsExW` (e.g., by `full_idd_control` or `monitor_role == "only"`).
/// Returns the number of detached physical monitors found.
pub fn recover_detached_physical_monitors(force_ccd_extend: bool) -> usize {
    crate::capture::attach_to_input_desktop();

    let all_active = enumerate_monitors();
    let mut active_physical: Vec<MonitorInfo> = all_active
        .iter()
        .filter(|m| !m.is_virtual)
        .cloned()
        .collect();
    let active_virtual: Vec<MonitorInfo> = all_active
        .iter()
        .filter(|m| m.is_virtual)
        .cloned()
        .collect();

    let mut detached_devices: Vec<(String, Vec<u16>)> = Vec::new();
    let mut idx: u32 = 0;
    unsafe {
        loop {
            let mut dd: DISPLAY_DEVICEW = std::mem::zeroed();
            dd.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(std::ptr::null(), idx, &mut dd, 0) == 0 {
                break;
            }
            idx += 1;

            if (dd.StateFlags & DISPLAY_DEVICE_MIRRORING_DRIVER) != 0 {
                continue;
            }
            let adapter_name = wide_to_string(&dd.DeviceString);
            if is_virtual_adapter(&adapter_name) {
                continue;
            }
            if (dd.StateFlags & DISPLAY_DEVICE_ACTIVE) != 0 {
                continue;
            }

            // Confirm an actual physical monitor is attached to this adapter output
            let mut mon_dd: DISPLAY_DEVICEW = std::mem::zeroed();
            mon_dd.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(dd.DeviceName.as_ptr(), 0, &mut mon_dd, 0) != 0 {
                let dev_name = wide_to_string(&dd.DeviceName);
                let dev_wide = str_to_wide(&dev_name);
                detached_devices.push((dev_name, dev_wide));
            }
        }
    }

    let detached_count = detached_devices.len();
    if detached_count == 0 && !force_ccd_extend {
        return 0;
    }

    if detached_count > 0 {
        println!(
            "[display] Recovering {} detached physical monitor(s)...",
            detached_count
        );
        let mut has_primary = active_physical.iter().any(|m| m.is_primary);
        let mut next_x: i32 = active_physical
            .iter()
            .map(|m| m.x + m.width as i32)
            .max()
            .unwrap_or(0);

        let mut staged_any = false;
        for (dev_name, dev_wide) in &detached_devices {
            unsafe {
                if let Some(mut dm) = find_restore_mode(dev_wide) {
                    let set_primary = !has_primary;
                    let (pos_x, pos_y) = if set_primary {
                        (0, 0)
                    } else {
                        (next_x, 0)
                    };
                    dm.dmFields = DM_POSITION | DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL;
                    if dm.dmBitsPerPel == 0 {
                        dm.dmBitsPerPel = 32;
                    }
                    if dm.dmDisplayFrequency > 0 {
                        dm.dmFields |= DM_DISPLAYFREQUENCY;
                    }
                    dm.Anonymous1.Anonymous2.dmPosition.x = pos_x;
                    dm.Anonymous1.Anonymous2.dmPosition.y = pos_y;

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
                    if res == DISP_CHANGE_SUCCESSFUL {
                        staged_any = true;
                        if set_primary {
                            has_primary = true;
                            next_x = next_x.max(dm.dmPelsWidth as i32);
                        } else {
                            next_x += dm.dmPelsWidth as i32;
                        }
                        println!(
                            "[display] Staged physical monitor recovery: {} ({}x{} at {},{})",
                            dev_name, dm.dmPelsWidth, dm.dmPelsHeight, pos_x, pos_y
                        );
                    }
                }
            }
        }
        if staged_any {
            // If we just promoted a recovered physical monitor to primary at (0,0),
            // shift any active virtual monitor away from (0,0) in the same batch so
            // ChangeDisplaySettingsExW doesn't reject overlapping primary coordinates.
            if active_physical.is_empty() && !active_virtual.is_empty() {
                let mut virt_x = next_x.max(1920);
                for v in &active_virtual {
                    let _ = stage_monitor_mode(
                        &v.device_name,
                        virt_x,
                        0,
                        v.width,
                        v.height,
                        v.refresh_hz,
                        false,
                    );
                    virt_x += v.width as i32;
                }
            }
            let _ = commit_display_changes();
            std::thread::sleep(std::time::Duration::from_millis(350));
            active_physical = enumerate_monitors()
                .into_iter()
                .filter(|m| !m.is_virtual)
                .collect();
        }
    }

    // Use Windows CCD SetDisplayConfig (Win+P -> Extend / External / Internal) if requested
    // or if any physical monitor is still inactive, ensuring Windows display topology is restored.
    let still_missing_phys = active_physical.is_empty() || (detached_count > 0 && active_physical.len() < detached_count);
    if force_ccd_extend || still_missing_phys {
        unsafe {
            let mut rc = SetDisplayConfig(
                0,
                std::ptr::null(),
                0,
                std::ptr::null(),
                SDC_TOPOLOGY_EXTEND | SDC_APPLY,
            );
            if rc != 0 {
                rc = SetDisplayConfig(
                    0,
                    std::ptr::null(),
                    0,
                    std::ptr::null(),
                    SDC_TOPOLOGY_EXTERNAL | SDC_APPLY,
                );
            }
            if rc != 0 {
                let _ = SetDisplayConfig(
                    0,
                    std::ptr::null(),
                    0,
                    std::ptr::null(),
                    SDC_TOPOLOGY_INTERNAL | SDC_APPLY,
                );
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(350));
    }

    detached_count
}

/// Safely unplugs the MyIDD virtual display while ensuring physical monitors are
/// recovered FIRST so Windows never drops to 0 active screens (no black screen flash).
/// Returns the number of active physical monitors after unplug.
pub fn unplug_virtual_and_recover_physical() -> Result<usize, String> {
    crate::capture::attach_to_input_desktop();

    // 1. Recover detached physical monitors BEFORE unplugging the virtual monitor.
    let recovered_before = recover_detached_physical_monitors(false);
    if recovered_before > 0 {
        std::thread::sleep(std::time::Duration::from_millis(300));
    }

    // 2. Unplug the virtual display via the driver control pipe.
    let st = idd_control::unplug_virtual_monitor();
    if !st.driver_connected || st.message.is_some() {
        return Err(st.message.unwrap_or_else(|| "IDD unplug failed".into()));
    }

    // 3. Wait for Windows to remove the MyIDD output.
    let monitors = wait_for_virtual_unplug(2000);
    let phys_after = physical_monitor_count(&monitors);

    // 4. If no physical monitor is active yet (e.g., it wasn't detected until virtual left),
    //    force CCD topology recovery (Extend / External / Internal).
    if phys_after == 0 {
        let _ = recover_detached_physical_monitors(true);
    }

    let final_monitors = enumerate_monitors();
    Ok(physical_monitor_count(&final_monitors))
}

/// Called when the server stops or is uninstalled:
/// 1. Recovers any detached/banned physical monitors so the desktop stays visible.
/// 2. Unplugs the MyIDD virtual display (and detaches any leftover virtual displays).
/// 3. Ensures physical monitors are active and extended cleanly.
pub fn restore_displays_on_shutdown() {
    crate::capture::attach_to_input_desktop();
    println!("[display] Cleaning up virtual displays and recovering physical monitors...");

    // 1. Recover detached physical monitors first so unplugging virtual display won't leave 0 screens
    let recovered_before = recover_detached_physical_monitors(false);

    // 2. Unplug the MyIDD virtual display via the driver control pipe
    let mut unplugged_virtual = false;
    let idd = idd_control::query_status();
    if idd.driver_connected && idd.plugged {
        let st = idd_control::unplug_virtual_monitor();
        if let Some(err) = st.message {
            eprintln!("[display] Virtual display unplug note: {}", err);
        } else {
            println!("[display] Unplugged MyIDD virtual display.");
            unplugged_virtual = true;
            // Wait up to 1.2s for Windows to remove the virtual monitor
            let start = std::time::Instant::now();
            while start.elapsed().as_millis() < 1200 {
                let mons = enumerate_monitors();
                if !mons.iter().any(|m| is_myidd_adapter(&m.adapter_name)) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
        }
    }

    // 3. If any virtual display is still active alongside physical monitors, detach it
    let monitors = enumerate_monitors();
    let phys: Vec<MonitorInfo> = monitors.iter().filter(|m| !m.is_virtual).cloned().collect();
    let virts: Vec<MonitorInfo> = monitors.iter().filter(|m| m.is_virtual).cloned().collect();
    if !virts.is_empty() && !phys.is_empty() {
        if !phys.iter().any(|m| m.is_primary) {
            if let Some(first_phys) = phys.first() {
                let _ = stage_monitor_mode(
                    &first_phys.device_name,
                    0,
                    0,
                    first_phys.width,
                    first_phys.height,
                    first_phys.refresh_hz,
                    true,
                );
            }
        }
        for v in &virts {
            let _ = detach_monitor(&v.device_name);
        }
        let _ = commit_display_changes();
        unplugged_virtual = true;
    }

    // 4. Final pass: if any physical monitor was detached or a virtual monitor was just removed
    //    and no physical monitor is active yet, apply CCD Extend topology to wake all physical screens.
    let after_phys = physical_monitor_count(&enumerate_monitors());
    let need_ccd = recovered_before > 0 || (unplugged_virtual && after_phys == 0);
    let recovered_after = recover_detached_physical_monitors(need_ccd);

    if recovered_before > 0 || recovered_after > 0 || unplugged_virtual {
        println!(
            "[display] Shutdown display cleanup complete (active physical monitors: {}).",
            physical_monitor_count(&enumerate_monitors())
        );
    }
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
