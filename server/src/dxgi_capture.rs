use crate::display::MonitorInfo;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_RESOURCE_MISC_GDI_COMPATIBLE, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIOutput1, IDXGIOutput5,
    IDXGIOutputDuplication, IDXGIResource, IDXGISurface1, DXGI_ERROR_ACCESS_LOST,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};

pub enum DxgiCaptureStatus {
    /// A fresh GPU texture was captured for this frame.
    FrameReady,
    /// Desktop did not change within `timeout_ms`; previous frame is still valid.
    NoChange,
    /// Duplication session was lost (desktop switch, resolution change, UAC, etc.).
    Lost(String),
}

pub struct DxgiCapturer {
    device_name: String,
    width: u32,
    height: u32,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    gpu_copy: ID3D11Texture2D,
    staging: Option<ID3D11Texture2D>,
    has_frame: bool,
}

// Owned exclusively by a single video capture thread.
unsafe impl Send for DxgiCapturer {}

impl DxgiCapturer {
    /// Creates a DXGI Desktop Duplication session for `monitor`.
    /// If `shared_device` is provided and lives on the same GPU adapter as `monitor`,
    /// reuses `shared_device` so captured textures can be fed directly into NVENC with zero copy.
    pub fn new(
        monitor: &MonitorInfo,
        shared_device: Option<&ID3D11Device>,
    ) -> Result<Self, String> {
        unsafe {
            let factory: IDXGIFactory1 =
                CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1: {}", e))?;

            let shared_luid = shared_device.and_then(device_adapter_luid);

            let mut found: Option<(IDXGIAdapter1, IDXGIOutput1, (u32, i32))> = None;
            let mut a_idx = 0u32;
            while let Ok(adapter) = factory.EnumAdapters1(a_idx) {
                a_idx += 1;
                let Ok(a_desc) = adapter.GetDesc1() else {
                    continue;
                };
                let luid = (a_desc.AdapterLuid.LowPart, a_desc.AdapterLuid.HighPart);
                let mut o_idx = 0u32;
                while let Ok(output) = adapter.EnumOutputs(o_idx) {
                    o_idx += 1;
                    let Ok(o_desc) = output.GetDesc() else {
                        continue;
                    };
                    let end = o_desc
                        .DeviceName
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(o_desc.DeviceName.len());
                    let out_name = String::from_utf16_lossy(&o_desc.DeviceName[..end]);
                    if out_name.eq_ignore_ascii_case(&monitor.device_name) {
                        if let Ok(output1) = output.cast::<IDXGIOutput1>() {
                            found = Some((adapter, output1, luid));
                            break;
                        }
                    }
                }
                if found.is_some() {
                    break;
                }
            }

            let (adapter, output1, adapter_luid) = found.ok_or_else(|| {
                format!(
                    "DXGI output not found for monitor {}",
                    monitor.device_name
                )
            })?;

            let device = if let (Some(sd), Some(sl)) = (shared_device, shared_luid) {
                if sl == adapter_luid {
                    sd.clone()
                } else {
                    create_d3d11_on_adapter(&adapter)?
                }
            } else {
                create_d3d11_on_adapter(&adapter)?
            };

            let context = device
                .GetImmediateContext()
                .map_err(|e| format!("GetImmediateContext: {}", e))?;

            // Prefer DXGI 1.5 IDXGIOutput5::DuplicateOutput1 (Parsec approach: handles HDR /
            // 10-bit / wide-color displays by requesting DWM-tonemapped BGRA8 directly),
            // falling back to DXGI 1.2 IDXGIOutput1::DuplicateOutput.
            let supported_formats = [DXGI_FORMAT_B8G8R8A8_UNORM];
            let duplication = if let Ok(output5) = output1.cast::<IDXGIOutput5>() {
                match output5.DuplicateOutput1(&device, 0, &supported_formats) {
                    Ok(dupl) => dupl,
                    Err(_) => output1
                        .DuplicateOutput(&device)
                        .map_err(|e| format!("DuplicateOutput({}): {}", monitor.device_name, e))?,
                }
            } else {
                output1
                    .DuplicateOutput(&device)
                    .map_err(|e| format!("DuplicateOutput({}): {}", monitor.device_name, e))?
            };

            let dupl_desc = duplication.GetDesc();
            let width = dupl_desc.ModeDesc.Width.max(monitor.width).max(1);
            let height = dupl_desc.ModeDesc.Height.max(monitor.height).max(1);

            let tex_desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0 as u32,
            };
            let mut gpu_copy: Option<ID3D11Texture2D> = None;
            device
                .CreateTexture2D(&tex_desc, None, Some(&mut gpu_copy))
                .map_err(|e| format!("CreateTexture2D(gpu_copy): {}", e))?;
            let gpu_copy = gpu_copy.ok_or_else(|| "CreateTexture2D returned null".to_string())?;

            Ok(Self {
                device_name: monitor.device_name.clone(),
                width,
                height,
                device,
                context,
                duplication,
                gpu_copy,
                staging: None,
                has_frame: false,
            })
        }
    }

    pub fn matches_monitor(&self, monitor: &MonitorInfo) -> bool {
        self.device_name.eq_ignore_ascii_case(&monitor.device_name)
            && self.width == monitor.width
            && self.height == monitor.height
    }

    pub fn shares_device_with(&self, other: &ID3D11Device) -> bool {
        self.device.as_raw() == other.as_raw()
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn gpu_texture(&self) -> &ID3D11Texture2D {
        &self.gpu_copy
    }

    pub fn has_frame(&self) -> bool {
        self.has_frame
    }

    /// Acquires the next desktop frame from DXGI Desktop Duplication and copies it on the GPU
    /// into `self.gpu_copy`, compositing the Windows mouse cursor if requested.
    pub fn acquire_frame(
        &mut self,
        timeout_ms: u32,
        monitor: &MonitorInfo,
        capture_cursor: bool,
    ) -> DxgiCaptureStatus {
        unsafe {
            let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut desktop_res: Option<IDXGIResource> = None;
            let res = self
                .duplication
                .AcquireNextFrame(timeout_ms, &mut frame_info, &mut desktop_res);

            match res {
                Ok(()) => {
                    let copied = if let Some(res_obj) = desktop_res {
                        if let Ok(src_tex) = res_obj.cast::<ID3D11Texture2D>() {
                            self.context.CopyResource(&self.gpu_copy, &src_tex);
                            if capture_cursor {
                                if let Ok(surf) = self.gpu_copy.cast::<IDXGISurface1>() {
                                    if let Ok(hdc) = surf.GetDC(false) {
                                        crate::capture::draw_cursor_if_visible(
                                            hdc.0 as _,
                                            monitor,
                                        );
                                        let _ = surf.ReleaseDC(None);
                                    }
                                }
                            }
                            self.has_frame = true;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    let _ = self.duplication.ReleaseFrame();
                    if copied {
                        DxgiCaptureStatus::FrameReady
                    } else {
                        DxgiCaptureStatus::NoChange
                    }
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => DxgiCaptureStatus::NoChange,
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                    DxgiCaptureStatus::Lost("DXGI_ERROR_ACCESS_LOST".into())
                }
                Err(e) => DxgiCaptureStatus::Lost(format!("AcquireNextFrame: {}", e)),
            }
        }
    }

    /// Reads the latest GPU-captured frame into a tightly packed top-down BGRA CPU buffer
    /// (used only for JPEG mode or cross-adapter fallback; still far faster than GDI BitBlt).
    pub fn read_bgra(&mut self, out: &mut Vec<u8>) -> Result<(u32, u32), String> {
        unsafe {
            if self.staging.is_none() {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: self.width,
                    Height: self.height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut stg: Option<ID3D11Texture2D> = None;
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut stg))
                    .map_err(|e| format!("CreateTexture2D(staging): {}", e))?;
                self.staging = stg;
            }
            let staging = self.staging.as_ref().unwrap();
            self.context.CopyResource(staging, &self.gpu_copy);

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| format!("Map(staging): {}", e))?;

            let row_bytes = (self.width as usize) * 4;
            let total = row_bytes * (self.height as usize);
            if out.len() != total {
                out.resize(total, 0);
            }

            let src_base = mapped.pData as *const u8;
            let pitch = mapped.RowPitch as usize;
            if pitch == row_bytes {
                std::ptr::copy_nonoverlapping(src_base, out.as_mut_ptr(), total);
            } else {
                for y in 0..(self.height as usize) {
                    std::ptr::copy_nonoverlapping(
                        src_base.add(y * pitch),
                        out.as_mut_ptr().add(y * row_bytes),
                        row_bytes,
                    );
                }
            }

            self.context.Unmap(staging, 0);
            Ok((self.width, self.height))
        }
    }
}

pub fn device_adapter_luid(device: &ID3D11Device) -> Option<(u32, i32)> {
    unsafe {
        let dxgi_dev: IDXGIDevice = device.cast().ok()?;
        let adapter = dxgi_dev.GetAdapter().ok()?;
        let desc = adapter.GetDesc().ok()?;
        Some((desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart))
    }
}

unsafe fn create_d3d11_on_adapter(adapter: &IDXGIAdapter1) -> Result<ID3D11Device, String> {
    let feature_levels = [D3D_FEATURE_LEVEL_11_0];
    let mut device: Option<ID3D11Device> = None;
    D3D11CreateDevice(
        adapter,
        D3D_DRIVER_TYPE_UNKNOWN,
        None,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        Some(&feature_levels),
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        None,
    )
    .map_err(|e| format!("D3D11CreateDevice(dxgi_capture): {}", e))?;
    let device = device.ok_or_else(|| "D3D11CreateDevice returned null".to_string())?;
    if let Ok(mt) = device.cast::<ID3D11Multithread>() {
        let _ = mt.SetMultithreadProtected(true);
    }
    Ok(device)
}
