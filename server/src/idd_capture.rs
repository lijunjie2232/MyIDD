//! Direct frame capture from MyIddDriver's IddCxSwapChain shared framebuffer
//! (`Global\MyIddSharedFrame` + `Global\MyIddFrameReady`).
//!
//! Because DWM composites the entire final virtual display image (including
//! `WDA_EXCLUDEFROMCAPTURE` / `WDA_MONITOR` windows, overlays, DirectComposition,
//! UAC, and secure desktop) directly into the IDD swapchain surface, reading from
//! this shared framebuffer bypasses DXGI Desktop Duplication's 4-client limit
//! (`DXGI_ERROR_NOT_CURRENTLY_AVAILABLE`) and DWM capture-exclusion filters.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{fence, AtomicI32, AtomicI64, Ordering};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS,
};
use windows_sys::Win32::System::Threading::{OpenEventW, WaitForSingleObject};

const SHARED_FRAME_MAPPING_NAME: &str = r"Global\MyIddSharedFrame";
const SHARED_FRAME_EVENT_NAME: &str = r"Global\MyIddFrameReady";
const SHARED_FRAME_MAGIC: u32 = 0x4444_494D; // 'MIDD'
const SHARED_FRAME_VERSION: u32 = 1;
const MAX_SHARED_WIDTH: u32 = 3840;
const MAX_SHARED_HEIGHT: u32 = 2160;
const SYNCHRONIZE_ACCESS: u32 = 0x0010_0000;

#[repr(C)]
struct SharedFrameHeader {
    magic: u32,
    version: u32,
    slot_stride: u32,
    header_size: u32,
    active_slot: AtomicI32,
    width: u32,
    height: u32,
    row_pitch: u32,
    dxgi_format: u32,
    reserved0: u32,
    frame_seq: AtomicI64,
    timestamp_qpc: AtomicI64,
    reader_heartbeat_ms: AtomicI64,
}

pub enum IddCaptureStatus {
    /// Fresh frame copied into caller's BGRA buffer.
    FrameReady { width: u32, height: u32 },
    /// No new frame arrived within `timeout_ms`; previous frame is still valid.
    NoChange,
    /// Shared framebuffer has no valid frames yet or became invalid.
    Unavailable,
}

pub struct IddSharedCapturer {
    mapping: HANDLE,
    view: *const u8,
    event: HANDLE,
    last_seq: i64,
    has_frame: bool,
    width: u32,
    height: u32,
}

// Owned exclusively by a single video capture thread.
unsafe impl Send for IddSharedCapturer {}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

impl IddSharedCapturer {
    /// Opens `Global\MyIddSharedFrame` created by `MyIddDriver`.
    pub fn open() -> Result<Self, String> {
        unsafe {
            let map_name = to_wide(SHARED_FRAME_MAPPING_NAME);
            let mapping = OpenFileMappingW(FILE_MAP_READ, 0, map_name.as_ptr());
            if mapping.is_null() {
                return Err("Global\\MyIddSharedFrame not available".into());
            }

            let view_addr = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
            if view_addr.Value.is_null() {
                CloseHandle(mapping);
                return Err("MapViewOfFile(MyIddSharedFrame) failed".into());
            }

            let view = view_addr.Value as *const u8;
            let hdr = &*(view as *const SharedFrameHeader);
            if hdr.magic != SHARED_FRAME_MAGIC || hdr.version != SHARED_FRAME_VERSION {
                UnmapViewOfFile(view_addr);
                CloseHandle(mapping);
                return Err("Invalid MyIddSharedFrame header".into());
            }

            let evt_name = to_wide(SHARED_FRAME_EVENT_NAME);
            let event = OpenEventW(SYNCHRONIZE_ACCESS, 0, evt_name.as_ptr());

            Ok(Self {
                mapping,
                view,
                event,
                last_seq: 0,
                has_frame: false,
                width: 0,
                height: 0,
            })
        }
    }

    pub fn has_frame(&self) -> bool {
        self.has_frame
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    fn header(&self) -> &SharedFrameHeader {
        unsafe { &*(self.view as *const SharedFrameHeader) }
    }

    /// Waits up to `timeout_ms` for a new frame from `MyIddDriver` and copies it into `out_bgra`.
    pub fn acquire_frame(&mut self, timeout_ms: u32, out_bgra: &mut Vec<u8>) -> IddCaptureStatus {
        let cur_seq = self.header().frame_seq.load(Ordering::Acquire);
        if cur_seq == 0 {
            // Driver has not received a swapchain frame yet; wait briefly on the event if available.
            if !self.event.is_null() && timeout_ms > 0 {
                unsafe {
                    WaitForSingleObject(self.event, timeout_ms);
                }
            }
            let after_seq = self.header().frame_seq.load(Ordering::Acquire);
            if after_seq == 0 {
                return IddCaptureStatus::Unavailable;
            }
        } else if cur_seq == self.last_seq {
            if !self.event.is_null() && timeout_ms > 0 {
                unsafe {
                    WaitForSingleObject(self.event, timeout_ms);
                }
            } else if timeout_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(timeout_ms.min(8) as u64));
            }
            let after_seq = self.header().frame_seq.load(Ordering::Acquire);
            if after_seq == self.last_seq {
                return IddCaptureStatus::NoChange;
            }
        }

        match self.read_latest_frame(out_bgra) {
            Some((w, h)) => IddCaptureStatus::FrameReady { width: w, height: h },
            None => IddCaptureStatus::Unavailable,
        }
    }

    /// Copies the latest completed frame from double-buffered shared memory without tearing.
    pub fn read_latest_frame(&mut self, out_bgra: &mut Vec<u8>) -> Option<(u32, u32)> {
        let hdr = self.header();
        for _ in 0..3 {
            let seq1 = hdr.frame_seq.load(Ordering::Acquire);
            if seq1 <= 0 {
                return None;
            }
            let slot = hdr.active_slot.load(Ordering::Acquire);
            let w = hdr.width;
            let h = hdr.height;
            let header_size = hdr.header_size as usize;
            let slot_stride = hdr.slot_stride as usize;

            if !(slot == 0 || slot == 1)
                || w == 0
                || h == 0
                || w > MAX_SHARED_WIDTH
                || h > MAX_SHARED_HEIGHT
            {
                return None;
            }

            let total_bytes = (w as usize) * (h as usize) * 4;
            if total_bytes > slot_stride {
                return None;
            }
            if out_bgra.len() != total_bytes {
                out_bgra.resize(total_bytes, 0);
            }

            unsafe {
                let src = self.view.add(header_size + (slot as usize) * slot_stride);
                std::ptr::copy_nonoverlapping(src, out_bgra.as_mut_ptr(), total_bytes);
            }
            fence(Ordering::Acquire);
            let seq2 = hdr.frame_seq.load(Ordering::Acquire);
            // Because writer alternates between slot 0 and slot 1, a difference of 0 or 1
            // guarantees our slot was never overwritten during the copy.
            if seq2.saturating_sub(seq1) <= 1 {
                self.last_seq = seq1;
                self.has_frame = true;
                self.width = w;
                self.height = h;
                return Some((w, h));
            }
        }
        None
    }
}

impl Drop for IddSharedCapturer {
    fn drop(&mut self) {
        unsafe {
            if !self.view.is_null() {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: self.view as *mut _,
                });
                self.view = std::ptr::null();
            }
            if !self.mapping.is_null() {
                CloseHandle(self.mapping);
                self.mapping = std::ptr::null_mut();
            }
            if !self.event.is_null() {
                CloseHandle(self.event);
                self.event = std::ptr::null_mut();
            }
        }
    }
}
