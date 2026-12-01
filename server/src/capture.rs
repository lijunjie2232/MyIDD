use crate::display::MonitorInfo;
use jpeg_encoder::{ColorType, Encoder};
use std::mem::size_of;
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HBITMAP, HDC,
    SRCCOPY,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop, SetThreadDesktop,
    HDESK, UOI_NAME,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DrawIconEx, GetCursorInfo, GetIconInfo, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, ICONINFO,
};

fn desktop_name(desk: HDESK) -> Option<String> {
    if desk.is_null() {
        return None;
    }
    unsafe {
        let mut buf = [0u16; 128];
        let mut needed: u32 = 0;
        if GetUserObjectInformationW(
            desk as *mut _,
            UOI_NAME as i32,
            buf.as_mut_ptr() as *mut _,
            (buf.len() * size_of::<u16>()) as u32,
            &mut needed,
        ) != 0
        {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            return Some(String::from_utf16_lossy(&buf[..end]));
        }
    }
    None
}

/// Switches the calling thread to the currently active Windows input desktop
/// (e.g., `Winlogon` on boot/login/lock/UAC screens or `Default` after sign-in).
/// Returns `true` if the thread switched to a different desktop.
pub fn attach_to_input_desktop() -> bool {
    const GENERIC_ALL: u32 = 0x1000_0000;
    const DESKTOP_FALLBACK_ACCESS: u32 = 0x0001 | 0x0002 | 0x0080 | 0x0100;
    unsafe {
        let mut input_desk = OpenInputDesktop(0, 0, GENERIC_ALL);
        if input_desk.is_null() {
            input_desk = OpenInputDesktop(0, 0, DESKTOP_FALLBACK_ACCESS);
        }
        if input_desk.is_null() {
            return false;
        }

        let cur_desk = GetThreadDesktop(GetCurrentThreadId());
        let cur_name = desktop_name(cur_desk);
        let new_name = desktop_name(input_desk);
        let switched = if cur_name != new_name || cur_name.is_none() {
            SetThreadDesktop(input_desk) != 0
        } else {
            false
        };
        CloseDesktop(input_desk);
        switched
    }
}

pub struct ScreenCapturer {
    mem_dc: HDC,
    bitmap: HBITMAP,
    bits_ptr: *mut u8,
    cap_w: u32,
    cap_h: u32,
    rgb_buf: Vec<u8>,
    jpeg_buf: Vec<u8>,
}

// ScreenCapturer is owned by a single capture thread at a time.
unsafe impl Send for ScreenCapturer {}

impl ScreenCapturer {
    pub fn new() -> Self {
        Self {
            mem_dc: std::ptr::null_mut(),
            bitmap: std::ptr::null_mut(),
            bits_ptr: std::ptr::null_mut(),
            cap_w: 0,
            cap_h: 0,
            rgb_buf: Vec::new(),
            jpeg_buf: Vec::with_capacity(256 * 1024),
        }
    }

    fn ensure_surface(&mut self, screen_dc: HDC, width: u32, height: u32) -> Result<(), String> {
        if self.cap_w == width && self.cap_h == height && !self.bitmap.is_null() {
            return Ok(());
        }
        self.cleanup();

        unsafe {
            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_null() {
                return Err("CreateCompatibleDC failed".into());
            }

            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = width as i32;
            bmi.bmiHeader.biHeight = -(height as i32); // Top-down DIB
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;

            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(
                mem_dc,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            if bmp.is_null() || bits.is_null() {
                DeleteDC(mem_dc);
                return Err("CreateDIBSection failed".into());
            }

            SelectObject(mem_dc, bmp);
            self.mem_dc = mem_dc;
            self.bitmap = bmp;
            self.bits_ptr = bits as *mut u8;
            self.cap_w = width;
            self.cap_h = height;
        }
        Ok(())
    }

    fn cleanup(&mut self) {
        unsafe {
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
                self.bitmap = std::ptr::null_mut();
            }
            if !self.mem_dc.is_null() {
                DeleteDC(self.mem_dc);
                self.mem_dc = std::ptr::null_mut();
            }
            self.bits_ptr = std::ptr::null_mut();
            self.cap_w = 0;
            self.cap_h = 0;
        }
    }

    /// Captures the target monitor directly into the internal top-down BGRA32 buffer
    /// and returns `(width, height, bgra_slice)`. Avoids RGB/JPEG conversion overhead when
    /// feeding a hardware H.264/H.265 encoder.
    pub fn capture_bgra(
        &mut self,
        monitor: &MonitorInfo,
        capture_cursor: bool,
    ) -> Result<(u32, u32, &[u8]), String> {
        if attach_to_input_desktop() {
            self.cleanup();
        }

        let src_w = monitor.width.max(1);
        let src_h = monitor.height.max(1);

        unsafe {
            let screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                return Err("GetDC(0) failed".into());
            }

            let ensure_res = self.ensure_surface(screen_dc, src_w, src_h);
            if let Err(e) = ensure_res {
                ReleaseDC(std::ptr::null_mut(), screen_dc);
                return Err(e);
            }

            let mut ok = BitBlt(
                self.mem_dc,
                0,
                0,
                src_w as i32,
                src_h as i32,
                screen_dc,
                monitor.x,
                monitor.y,
                SRCCOPY | CAPTUREBLT,
            );
            if ok == 0 {
                ok = BitBlt(
                    self.mem_dc,
                    0,
                    0,
                    src_w as i32,
                    src_h as i32,
                    screen_dc,
                    monitor.x,
                    monitor.y,
                    SRCCOPY,
                );
            }
            ReleaseDC(std::ptr::null_mut(), screen_dc);

            let bgra_len = (src_w as usize) * (src_h as usize) * 4;
            if ok == 0 {
                // Dark fallback frame on locked desktop / Session 0 so stream stays alive
                std::ptr::write_bytes(self.bits_ptr, 18, bgra_len);
            } else if capture_cursor {
                draw_cursor_if_visible(self.mem_dc, monitor);
            }

            let bgra = std::slice::from_raw_parts(self.bits_ptr, bgra_len);
            Ok((src_w, src_h, bgra))
        }
    }

    /// Encodes a tightly packed top-down BGRA32 buffer into JPEG with optional downscaling.
    pub fn encode_bgra_to_jpeg(
        &mut self,
        bgra: &[u8],
        src_w: u32,
        src_h: u32,
        scale: f32,
        quality: u8,
    ) -> Result<(u16, u16, Vec<u8>), String> {
        let out_w = ((src_w as f32 * scale).round() as u32).clamp(64, src_w);
        let out_h = ((src_h as f32 * scale).round() as u32).clamp(64, src_h);

        self.rgb_buf.clear();
        self.rgb_buf
            .resize((out_w as usize) * (out_h as usize) * 3, 0);

        if out_w == src_w && out_h == src_h {
            let mut dst = 0;
            for px in bgra.chunks_exact(4) {
                self.rgb_buf[dst] = px[2]; // R
                self.rgb_buf[dst + 1] = px[1]; // G
                self.rgb_buf[dst + 2] = px[0]; // B
                dst += 3;
            }
        } else {
            let x_step = (src_w as f32) / (out_w as f32);
            let y_step = (src_h as f32) / (out_h as f32);
            let stride = (src_w as usize) * 4;
            let mut dst = 0;
            for oy in 0..out_h {
                let sy = ((oy as f32 * y_step) as usize).min(src_h as usize - 1);
                let row_off = sy * stride;
                for ox in 0..out_w {
                    let sx = ((ox as f32 * x_step) as usize).min(src_w as usize - 1);
                    let src_off = row_off + sx * 4;
                    self.rgb_buf[dst] = bgra[src_off + 2];
                    self.rgb_buf[dst + 1] = bgra[src_off + 1];
                    self.rgb_buf[dst + 2] = bgra[src_off];
                    dst += 3;
                }
            }
        }

        self.jpeg_buf.clear();
        let encoder = Encoder::new(&mut self.jpeg_buf, quality);
        encoder
            .encode(&self.rgb_buf, out_w as u16, out_h as u16, ColorType::Rgb)
            .map_err(|e| format!("JPEG encode failed: {}", e))?;

        Ok((out_w as u16, out_h as u16, self.jpeg_buf.clone()))
    }

    /// Captures the target monitor and returns `(encoded_width, encoded_height, jpeg_bytes)`.
    pub fn capture_jpeg(
        &mut self,
        monitor: &MonitorInfo,
        scale: f32,
        quality: u8,
        capture_cursor: bool,
    ) -> Result<(u16, u16, Vec<u8>), String> {
        // Ensure we are attached to the active input desktop (Winlogon / Default / UAC).
        // If the desktop changed, drop cached GDI objects so they are recreated on the new desktop.
        if attach_to_input_desktop() {
            self.cleanup();
        }

        let src_w = monitor.width.max(1);
        let src_h = monitor.height.max(1);

        unsafe {
            let screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                return Err("GetDC(0) failed".into());
            }

            let ensure_res = self.ensure_surface(screen_dc, src_w, src_h);
            if let Err(e) = ensure_res {
                ReleaseDC(std::ptr::null_mut(), screen_dc);
                return Err(e);
            }

            let mut ok = BitBlt(
                self.mem_dc,
                0,
                0,
                src_w as i32,
                src_h as i32,
                screen_dc,
                monitor.x,
                monitor.y,
                SRCCOPY | CAPTUREBLT,
            );
            if ok == 0 {
                ok = BitBlt(
                    self.mem_dc,
                    0,
                    0,
                    src_w as i32,
                    src_h as i32,
                    screen_dc,
                    monitor.x,
                    monitor.y,
                    SRCCOPY,
                );
            }
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            if ok == 0 {
                // On locked desktop / Session 0 / headless fallback, return a dark frame
                // rather than stalling the stream so the client stays responsive.
                let out_w = ((src_w as f32 * scale).round() as u32).clamp(64, src_w);
                let out_h = ((src_h as f32 * scale).round() as u32).clamp(64, src_h);
                self.rgb_buf.clear();
                self.rgb_buf
                    .resize((out_w as usize) * (out_h as usize) * 3, 18);
                self.jpeg_buf.clear();
                let encoder = Encoder::new(&mut self.jpeg_buf, quality);
                encoder
                    .encode(&self.rgb_buf, out_w as u16, out_h as u16, ColorType::Rgb)
                    .map_err(|e| format!("Fallback JPEG encode failed: {}", e))?;
                return Ok((out_w as u16, out_h as u16, self.jpeg_buf.clone()));
            }

            if capture_cursor {
                draw_cursor_if_visible(self.mem_dc, monitor);
            }

            let bgra_len = (src_w as usize) * (src_h as usize) * 4;
            let bgra = std::slice::from_raw_parts(self.bits_ptr, bgra_len);

            let out_w = ((src_w as f32 * scale).round() as u32).clamp(64, src_w);
            let out_h = ((src_h as f32 * scale).round() as u32).clamp(64, src_h);

            self.rgb_buf.clear();
            self.rgb_buf
                .resize((out_w as usize) * (out_h as usize) * 3, 0);

            if out_w == src_w && out_h == src_h {
                let mut dst = 0;
                for px in bgra.chunks_exact(4) {
                    self.rgb_buf[dst] = px[2]; // R
                    self.rgb_buf[dst + 1] = px[1]; // G
                    self.rgb_buf[dst + 2] = px[0]; // B
                    dst += 3;
                }
            } else {
                // Fast nearest-neighbor scaling with BGRA -> RGB conversion
                let x_step = (src_w as f32) / (out_w as f32);
                let y_step = (src_h as f32) / (out_h as f32);
                let stride = (src_w as usize) * 4;
                let mut dst = 0;
                for oy in 0..out_h {
                    let sy = ((oy as f32 * y_step) as usize).min(src_h as usize - 1);
                    let row_off = sy * stride;
                    for ox in 0..out_w {
                        let sx = ((ox as f32 * x_step) as usize).min(src_w as usize - 1);
                        let src_off = row_off + sx * 4;
                        self.rgb_buf[dst] = bgra[src_off + 2];
                        self.rgb_buf[dst + 1] = bgra[src_off + 1];
                        self.rgb_buf[dst + 2] = bgra[src_off];
                        dst += 3;
                    }
                }
            }

            self.jpeg_buf.clear();
            let encoder = Encoder::new(&mut self.jpeg_buf, quality);
            encoder
                .encode(&self.rgb_buf, out_w as u16, out_h as u16, ColorType::Rgb)
                .map_err(|e| format!("JPEG encode failed: {}", e))?;

            Ok((out_w as u16, out_h as u16, self.jpeg_buf.clone()))
        }
    }
}

impl Drop for ScreenCapturer {
    fn drop(&mut self) {
        self.cleanup();
    }
}

pub(crate) unsafe fn draw_cursor_if_visible(mem_dc: HDC, monitor: &MonitorInfo) {
    let mut ci: CURSORINFO = std::mem::zeroed();
    ci.cbSize = size_of::<CURSORINFO>() as u32;
    if GetCursorInfo(&mut ci) == 0 || (ci.flags & CURSOR_SHOWING) == 0 || ci.hCursor.is_null() {
        return;
    }

    let mut cx = ci.ptScreenPos.x - monitor.x;
    let mut cy = ci.ptScreenPos.y - monitor.y;

    let mut icon_info: ICONINFO = std::mem::zeroed();
    if GetIconInfo(ci.hCursor, &mut icon_info) != 0 {
        cx -= icon_info.xHotspot as i32;
        cy -= icon_info.yHotspot as i32;
        if !icon_info.hbmMask.is_null() {
            DeleteObject(icon_info.hbmMask);
        }
        if !icon_info.hbmColor.is_null() {
            DeleteObject(icon_info.hbmColor);
        }
    }

    if cx >= -64 && cy >= -64 && cx < monitor.width as i32 + 64 && cy < monitor.height as i32 + 64 {
        DrawIconEx(
            mem_dc,
            cx,
            cy,
            ci.hCursor,
            0,
            0,
            0,
            std::ptr::null_mut(),
            DI_NORMAL,
        );
    }
}
