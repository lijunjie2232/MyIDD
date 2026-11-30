use crate::{display, idd_control, server};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, NO_ERROR, WAIT_OBJECT_0};
use windows_sys::Win32::Security::{
    DuplicateTokenEx, SecurityIdentification, SetTokenInformation, TokenPrimary, TokenSessionId,
    TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
    TOKEN_QUERY,
};
use windows_sys::Win32::System::RemoteDesktop::{WTSGetActiveConsoleSessionId, WTSQueryUserToken};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, ControlService, CreateServiceW, DeleteService, OpenSCManagerW,
    OpenServiceW, QueryServiceStatus, RegisterServiceCtrlHandlerExW, SetServiceStatus,
    StartServiceCtrlDispatcherW, StartServiceW, SC_MANAGER_ALL_ACCESS, SERVICE_ACCEPT_SHUTDOWN,
    SERVICE_ACCEPT_STOP, SERVICE_ALL_ACCESS, SERVICE_AUTO_START, SERVICE_CONTROL_SHUTDOWN,
    SERVICE_CONTROL_STOP, SERVICE_ERROR_NORMAL, SERVICE_RUNNING, SERVICE_START_PENDING,
    SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOPPED, SERVICE_STOP_PENDING,
    SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateProcessAsUserW, GetCurrentProcess, OpenEventW, OpenProcessToken,
    ResetEvent, SetEvent, TerminateProcess, WaitForSingleObject, CREATE_NO_WINDOW,
    PROCESS_INFORMATION, STARTUPINFOW, SYNCHRONIZATION_SYNCHRONIZE,
};

pub const SERVICE_NAME: &str = "MyIddHostService";
pub const SERVICE_DISPLAY_NAME: &str = "MyIDD Remote Display Host Service";
const AGENT_STOP_EVENT_NAME: &str = r"Global\MyIddAgentStopEvent";

static STOP_FLAG: OnceLock<Arc<AtomicBool>> = OnceLock::new();
static CONFIG_PATH: OnceLock<PathBuf> = OnceLock::new();
static mut STATUS_HANDLE: SERVICE_STATUS_HANDLE = std::ptr::null_mut();

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub fn install_service(config_path: Option<PathBuf>) -> Result<(), String> {
    let exe_path = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut bin_cmd = format!("\"{}\" --service", exe_path.display());
    if let Some(cfg) = config_path {
        bin_cmd.push_str(&format!(" --config \"{}\"", cfg.display()));
    }

    let svc_name = to_wide(SERVICE_NAME);
    let disp_name = to_wide(SERVICE_DISPLAY_NAME);
    let bin_wide = to_wide(&bin_cmd);

    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_ALL_ACCESS);
        if scm.is_null() {
            return Err(format!(
                "OpenSCManagerW failed (error {}). Run as Administrator.",
                GetLastError()
            ));
        }

        let svc = CreateServiceW(
            scm,
            svc_name.as_ptr(),
            disp_name.as_ptr(),
            SERVICE_ALL_ACCESS,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            bin_wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        );

        if svc.is_null() {
            let err = GetLastError();
            CloseServiceHandle(scm);
            return Err(format!("CreateServiceW failed (error {})", err));
        }

        let started = StartServiceW(svc, 0, std::ptr::null());
        let start_err = if started == 0 {
            Some(GetLastError())
        } else {
            None
        };

        CloseServiceHandle(svc);
        CloseServiceHandle(scm);

        println!("Installed Windows Service '{}' ({})", SERVICE_NAME, bin_cmd);
        if let Some(e) = start_err {
            println!(
                "Service created; start returned code {} (start manually via `sc start {}`).",
                e, SERVICE_NAME
            );
        } else {
            println!("Service '{}' started successfully.", SERVICE_NAME);
        }
    }
    Ok(())
}

pub fn uninstall_service() -> Result<(), String> {
    let svc_name = to_wide(SERVICE_NAME);
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_ALL_ACCESS);
        if scm.is_null() {
            return Err(format!(
                "OpenSCManagerW failed (error {}). Run as Administrator.",
                GetLastError()
            ));
        }
        let svc = OpenServiceW(scm, svc_name.as_ptr(), SERVICE_ALL_ACCESS);
        if svc.is_null() {
            let err = GetLastError();
            CloseServiceHandle(scm);
            display::restore_displays_on_shutdown();
            return Err(format!("OpenServiceW failed (error {})", err));
        }

        let mut status: SERVICE_STATUS = std::mem::zeroed();
        let _ = ControlService(svc, SERVICE_CONTROL_STOP, &mut status);
        // Wait up to 5 seconds for the service & its desktop agent to finish display cleanup
        for _ in 0..50 {
            if QueryServiceStatus(svc, &mut status) != 0 && status.dwCurrentState == SERVICE_STOPPED
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        let ok = DeleteService(svc);
        let err = GetLastError();
        CloseServiceHandle(svc);
        CloseServiceHandle(scm);

        // Always unplug any virtual displays and recover detached physical monitors directly
        // in the uninstalling interactive session as a guaranteed safety net.
        display::restore_displays_on_shutdown();

        if ok == 0 {
            return Err(format!("DeleteService failed (error {})", err));
        }
        println!("Uninstalled Windows Service '{}'.", SERVICE_NAME);
    }
    Ok(())
}

pub fn run_windows_service(config_path: PathBuf) -> Result<(), String> {
    let _ = CONFIG_PATH.set(config_path);
    let _ = STOP_FLAG.set(Arc::new(AtomicBool::new(false)));

    let mut svc_name = to_wide(SERVICE_NAME);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: svc_name.as_mut_ptr(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW {
            lpServiceName: std::ptr::null_mut(),
            lpServiceProc: None,
        },
    ];

    unsafe {
        if StartServiceCtrlDispatcherW(table.as_ptr()) == 0 {
            return Err(format!(
                "StartServiceCtrlDispatcherW failed (error {}). Use `--console` when running directly.",
                GetLastError()
            ));
        }
    }
    Ok(())
}

unsafe extern "system" fn service_ctrl_handler(
    control: u32,
    _event_type: u32,
    _event_data: *mut std::ffi::c_void,
    _context: *mut std::ffi::c_void,
) -> u32 {
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            set_service_status(SERVICE_STOP_PENDING, 0);
            if let Some(flag) = STOP_FLAG.get() {
                flag.store(true, Ordering::SeqCst);
            }
            NO_ERROR
        }
        _ => NO_ERROR,
    }
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
    let svc_name = to_wide(SERVICE_NAME);
    STATUS_HANDLE = RegisterServiceCtrlHandlerExW(
        svc_name.as_ptr(),
        Some(service_ctrl_handler),
        std::ptr::null_mut(),
    );
    if STATUS_HANDLE.is_null() {
        return;
    }

    set_service_status(SERVICE_START_PENDING, 0);
    set_service_status(SERVICE_RUNNING, 0);

    let stop = STOP_FLAG
        .get()
        .cloned()
        .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
    let cfg_path = CONFIG_PATH
        .get()
        .cloned()
        .unwrap_or_else(crate::config::ServerConfig::default_config_path);

    // Create named stop event so we can ask the interactive desktop agent to shut down
    // cleanly (unplugging virtual displays & restoring physical monitors in Session 1+).
    let stop_event_name = to_wide(AGENT_STOP_EVENT_NAME);
    let stop_event = CreateEventW(std::ptr::null(), 1, 0, stop_event_name.as_ptr());
    if !stop_event.is_null() {
        ResetEvent(stop_event);
    }

    // Session 0 Isolation Supervisor:
    // Windows Services run in Session 0 and cannot directly capture the user's desktop
    // or call SendInput to Session 1+. We spawn `myidd-server.exe --agent` in the active
    // interactive console session using WTSGetActiveConsoleSessionId + CreateProcessAsUserW.
    let mut active_child: Option<(u32, HANDLE)> = None;

    while !stop.load(Ordering::Relaxed) {
        let session_id = WTSGetActiveConsoleSessionId();

        // Check if current child exited or session changed
        if let Some((child_sess, child_proc)) = active_child {
            let exited = WaitForSingleObject(child_proc, 0) == WAIT_OBJECT_0;
            if exited || (session_id != 0xFFFF_FFFF && session_id != child_sess) {
                if !exited {
                    TerminateProcess(child_proc, 0);
                }
                CloseHandle(child_proc);
                active_child = None;
            }
        }

        if active_child.is_none() && session_id != 0xFFFF_FFFF {
            if !stop_event.is_null() {
                ResetEvent(stop_event);
            }
            if let Some(proc_handle) = spawn_session_agent(session_id, &cfg_path) {
                active_child = Some((session_id, proc_handle));
            } else {
                // Fallback: if no interactive user token exists yet (e.g., before login), wait & retry
                std::thread::sleep(Duration::from_secs(2));
            }
        }

        std::thread::sleep(Duration::from_millis(500));
    }

    // Signal agent to shut down gracefully so it can restore displays in the active desktop session
    if !stop_event.is_null() {
        SetEvent(stop_event);
    }
    if let Some((_, child_proc)) = active_child {
        if WaitForSingleObject(child_proc, 4000) != WAIT_OBJECT_0 {
            TerminateProcess(child_proc, 0);
        }
        CloseHandle(child_proc);
    }
    if !stop_event.is_null() {
        CloseHandle(stop_event);
    }

    // Safety net from Session 0: ensure the IDD virtual display is unplugged even if no agent ran
    let idd = idd_control::query_status();
    if idd.driver_connected && idd.plugged {
        let _ = idd_control::unplug_virtual_monitor();
    }

    set_service_status(SERVICE_STOPPED, 0);
}

unsafe fn spawn_session_agent(session_id: u32, config_path: &PathBuf) -> Option<HANDLE> {
    // Prefer duplicating the LocalSystem service token and assigning it to `session_id`.
    // Unlike WTSQueryUserToken (which fails before any user logs in and cannot access the
    // Winlogon secure desktop), a SYSTEM token in the active console session works on the
    // Windows boot/login screen, lock screen, UAC prompts, and normal user desktop alike.
    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
    let mut spawn_token: HANDLE = std::ptr::null_mut();

    let mut self_token: HANDLE = std::ptr::null_mut();
    if OpenProcessToken(
        GetCurrentProcess(),
        TOKEN_DUPLICATE
            | TOKEN_ASSIGN_PRIMARY
            | TOKEN_QUERY
            | TOKEN_ADJUST_DEFAULT
            | TOKEN_ADJUST_SESSIONID,
        &mut self_token,
    ) != 0
    {
        let mut dup_token: HANDLE = std::ptr::null_mut();
        if DuplicateTokenEx(
            self_token,
            MAXIMUM_ALLOWED,
            std::ptr::null(),
            SecurityIdentification,
            TokenPrimary,
            &mut dup_token,
        ) != 0
        {
            let sess = session_id;
            if SetTokenInformation(
                dup_token,
                TokenSessionId,
                &sess as *const u32 as *const std::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            ) != 0
            {
                spawn_token = dup_token;
            } else {
                CloseHandle(dup_token);
            }
        }
        CloseHandle(self_token);
    }

    // Fallback to logged-in user token if SYSTEM token duplication was unavailable
    if spawn_token.is_null() {
        if WTSQueryUserToken(session_id, &mut spawn_token) == 0 {
            return None;
        }
    }

    let exe_path = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => {
            CloseHandle(spawn_token);
            return None;
        }
    };
    let cmd_str = format!(
        "\"{}\" --agent --config \"{}\"",
        exe_path.display(),
        config_path.display()
    );
    let mut cmd_wide = to_wide(&cmd_str);
    // Launch into winsta0\default; capture/input threads dynamically switch to
    // the active input desktop (Winlogon / Default / UAC) via OpenInputDesktop.
    let mut desktop_wide = to_wide("winsta0\\default");

    let mut si: STARTUPINFOW = std::mem::zeroed();
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    si.lpDesktop = desktop_wide.as_mut_ptr();

    let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
    let ok = CreateProcessAsUserW(
        spawn_token,
        std::ptr::null(),
        cmd_wide.as_mut_ptr(),
        std::ptr::null(),
        std::ptr::null(),
        0,
        CREATE_NO_WINDOW,
        std::ptr::null(),
        std::ptr::null(),
        &si,
        &mut pi,
    );
    CloseHandle(spawn_token);

    if ok == 0 {
        return None;
    }
    CloseHandle(pi.hThread);
    Some(pi.hProcess)
}

unsafe fn set_service_status(state: u32, exit_code: u32) {
    if STATUS_HANDLE.is_null() {
        return;
    }
    let controls = if state == SERVICE_RUNNING {
        SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
    } else {
        0
    };
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: controls,
        dwWin32ExitCode: exit_code,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: 3000,
    };
    SetServiceStatus(STATUS_HANDLE, &status);
}

/// Runs the server in interactive desktop agent mode (invoked by the Windows Service).
pub fn run_agent(config_path: PathBuf) -> Result<(), String> {
    let stop_flag = Arc::new(AtomicBool::new(false));
    let watcher_flag = Arc::clone(&stop_flag);
    std::thread::spawn(move || {
        let ev_name = to_wide(AGENT_STOP_EVENT_NAME);
        unsafe {
            let ev = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, ev_name.as_ptr());
            if !ev.is_null() {
                while !watcher_flag.load(Ordering::Relaxed) {
                    if WaitForSingleObject(ev, 250) == WAIT_OBJECT_0 {
                        watcher_flag.store(true, Ordering::SeqCst);
                        break;
                    }
                }
                CloseHandle(ev);
            }
        }
    });
    server::run_server(config_path, None, true, Some(stop_flag))
}
