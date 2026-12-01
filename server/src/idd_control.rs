use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, OPEN_EXISTING,
};
use windows_sys::Win32::System::Pipes::WaitNamedPipeW;

const PIPE_NAME: &str = r"\\.\pipe\MyIddDriverCtrl";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct IddDriverStatus {
    pub driver_connected: bool,
    pub plugged: bool,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
    #[serde(default)]
    pub shared_frame_ready: bool,
    #[serde(default)]
    pub shared_frame_seq: i64,
    pub message: Option<String>,
}

#[derive(Deserialize)]
struct PipeReply {
    ok: bool,
    #[serde(default)]
    plugged: bool,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default)]
    refresh_hz: u32,
    #[serde(default)]
    shared_frame_ready: bool,
    #[serde(default)]
    shared_frame_seq: i64,
    error: Option<String>,
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn send_pipe_command(cmd: &str) -> Result<PipeReply, String> {
    let wide = to_wide(PIPE_NAME);
    unsafe {
        let mut handle = INVALID_HANDLE_VALUE;
        for attempt in 0..3 {
            if WaitNamedPipeW(wide.as_ptr(), 250) != 0 {
                handle = CreateFileW(
                    wide.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    std::ptr::null_mut(),
                );
                if handle != INVALID_HANDLE_VALUE {
                    break;
                }
            }
            if attempt < 2 {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
        if handle == INVALID_HANDLE_VALUE {
            return Err(
                "MyIddDriver control pipe not available (driver not installed or not running)"
                    .into(),
            );
        }

        let mut written: u32 = 0;
        let ok = WriteFile(
            handle,
            cmd.as_ptr(),
            cmd.len() as u32,
            &mut written,
            std::ptr::null_mut(),
        );
        if ok == 0 {
            CloseHandle(handle);
            return Err("Failed to write command to MyIddDriver".into());
        }

        let mut buf = [0u8; 1024];
        let mut read_bytes: u32 = 0;
        let ok = ReadFile(
            handle,
            buf.as_mut_ptr(),
            buf.len() as u32,
            &mut read_bytes,
            std::ptr::null_mut(),
        );
        CloseHandle(handle);

        if ok == 0 || read_bytes == 0 {
            return Err("Empty response from MyIddDriver".into());
        }
        let text = String::from_utf8_lossy(&buf[..read_bytes as usize]);
        serde_json::from_str::<PipeReply>(text.trim())
            .map_err(|e| format!("Invalid driver JSON reply: {}", e))
    }
}

pub fn query_status() -> IddDriverStatus {
    match send_pipe_command("STATUS\n") {
        Ok(reply) => IddDriverStatus {
            driver_connected: true,
            plugged: reply.plugged,
            width: reply.width,
            height: reply.height,
            refresh_hz: reply.refresh_hz,
            shared_frame_ready: reply.shared_frame_ready,
            shared_frame_seq: reply.shared_frame_seq,
            message: reply.error,
        },
        Err(e) => IddDriverStatus {
            driver_connected: false,
            plugged: false,
            width: 0,
            height: 0,
            refresh_hz: 0,
            shared_frame_ready: false,
            shared_frame_seq: 0,
            message: Some(e),
        },
    }
}

pub fn plug_virtual_monitor(width: u32, height: u32, hz: u32) -> IddDriverStatus {
    match send_pipe_command(&format!("PLUG {} {} {}\n", width, height, hz)) {
        Ok(reply) => IddDriverStatus {
            driver_connected: true,
            plugged: reply.plugged,
            width: reply.width,
            height: reply.height,
            refresh_hz: reply.refresh_hz,
            shared_frame_ready: reply.shared_frame_ready,
            shared_frame_seq: reply.shared_frame_seq,
            message: if reply.ok { None } else { reply.error },
        },
        Err(e) => IddDriverStatus {
            driver_connected: false,
            message: Some(e),
            ..Default::default()
        },
    }
}

pub fn unplug_virtual_monitor() -> IddDriverStatus {
    match send_pipe_command("UNPLUG\n") {
        Ok(reply) => IddDriverStatus {
            driver_connected: true,
            plugged: reply.plugged,
            width: reply.width,
            height: reply.height,
            refresh_hz: reply.refresh_hz,
            shared_frame_ready: reply.shared_frame_ready,
            shared_frame_seq: reply.shared_frame_seq,
            message: if reply.ok { None } else { reply.error },
        },
        Err(e) => IddDriverStatus {
            driver_connected: false,
            message: Some(e),
            ..Default::default()
        },
    }
}

pub fn set_virtual_mode(width: u32, height: u32, hz: u32) -> IddDriverStatus {
    match send_pipe_command(&format!("SET_MODE {} {} {}\n", width, height, hz)) {
        Ok(reply) => IddDriverStatus {
            driver_connected: true,
            plugged: reply.plugged,
            width: reply.width,
            height: reply.height,
            refresh_hz: reply.refresh_hz,
            shared_frame_ready: reply.shared_frame_ready,
            shared_frame_seq: reply.shared_frame_seq,
            message: if reply.ok { None } else { reply.error },
        },
        Err(e) => IddDriverStatus {
            driver_connected: false,
            message: Some(e),
            ..Default::default()
        },
    }
}
