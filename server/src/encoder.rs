use std::sync::OnceLock;
use windows::core::{Interface, GUID, PWSTR, VARIANT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    ID3D11VideoContext, ID3D11VideoDevice, ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator,
    ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView, D3D11_BIND_RENDER_TARGET,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
    D3D11_VIDEO_PROCESSOR_COLOR_SPACE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
    D3D11_VPIV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2D, D3D11_TEX2D_VPIV,
    D3D11_TEX2D_VPOV,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1};
use windows::Win32::Media::MediaFoundation::{
    eAVEncCommonRateControlMode_CBR, eAVEncH264VProfile_Main, eAVEncH265VProfile_Main_420_8,
    ICodecAPI, IMF2DBuffer, IMFActivate, IMFDXGIDeviceManager, IMFMediaEventGenerator,
    IMFMediaType, IMFSample, IMFTransform, MFCreateDXGIDeviceManager, MFCreateDXGISurfaceBuffer,
    MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFStartup, MFTEnumEx,
    MFMediaType_Video, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12,
    MFVideoInterlace_Progressive, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_ASYNCMFT,
    MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
    MFT_FRIENDLY_NAME_Attribute, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
    MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_SUBTYPE,
    MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION, MFSTARTUP_NOSOCKET,
    MFSampleExtension_CleanPoint, METransformHaveOutput, METransformNeedInput,
};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

// Standard Media Foundation CodecAPI GUIDs
const CODECAPI_AV_LOW_LATENCY_MODE: GUID =
    GUID::from_u128(0x9c27891a_ed7a_40e1_88e8_b22727a024ee);
const CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE: GUID =
    GUID::from_u128(0x1c0608e9_370c_4710_8a58_cb6181c42423);
const CODECAPI_AV_ENC_COMMON_MEAN_BIT_RATE: GUID =
    GUID::from_u128(0xf7222374_2144_4815_b550_a37f8e12ee52);
const CODECAPI_AV_ENC_COMMON_QUALITY_VS_SPEED: GUID =
    GUID::from_u128(0x98332df8_03cd_476b_89fa_3f9e442dec9f);
const CODECAPI_AV_ENC_COMMON_BUFFER_SIZE: GUID =
    GUID::from_u128(0x0db96574_b6a4_4c8b_8106_3773de0310cd);
const CODECAPI_AV_ENC_MPV_GOP_SIZE: GUID =
    GUID::from_u128(0x95f31b26_95a4_41aa_9303_246a7fc6eef1);
const CODECAPI_AV_ENC_MPV_DEFAULT_B_PICTURE_COUNT: GUID =
    GUID::from_u128(0x8d390aac_dc5c_4200_b57f_814d04babab2);
const CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME: GUID =
    GUID::from_u128(0x398c1b98_8353_475a_9ef2_8f265d260345);

static MF_INIT: OnceLock<Result<(), String>> = OnceLock::new();

fn ensure_mf_started() -> Result<(), String> {
    MF_INIT
        .get_or_init(|| unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)
                .map_err(|e| format!("MFStartup failed: {}", e))
        })
        .clone()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    Jpeg = 0,
    H264 = 1,
    H265 = 2,
}

impl VideoCodec {
    pub fn from_config_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "h265" | "hevc" => Self::H265,
            "h264" | "avc" => Self::H264,
            _ => Self::Jpeg,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Jpeg => "jpeg",
            Self::H264 => "h264",
            Self::H265 => "h265",
        }
    }

    pub fn wire_id(self) -> u8 {
        self as u8
    }

    fn mf_subtype(self) -> GUID {
        match self {
            Self::H265 => MFVideoFormat_HEVC,
            _ => MFVideoFormat_H264,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncoderPreference {
    Auto,
    HardwareOnly,
    Software,
}

impl EncoderPreference {
    pub fn from_config_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "hardware_only" | "hw" => Self::HardwareOnly,
            "software" | "sw" => Self::Software,
            _ => Self::Auto,
        }
    }
}

pub struct EncodedFrame {
    pub codec: VideoCodec,
    pub width: u16,
    pub height: u16,
    pub is_keyframe: bool,
    pub data: Vec<u8>,
}

struct GpuNv12Converter {
    src_w: u32,
    src_h: u32,
    imm_ctx: ID3D11DeviceContext,
    video_device: ID3D11VideoDevice,
    video_ctx: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    nv12_tex: ID3D11Texture2D,
    output_view: ID3D11VideoProcessorOutputView,
}

pub struct MfVideoEncoder {
    codec: VideoCodec,
    width: u32,
    height: u32,
    fps: u32,
    is_hardware: bool,
    is_async: bool,
    encoder_name: String,
    transform: IMFTransform,
    event_gen: Option<IMFMediaEventGenerator>,
    codec_api: Option<ICodecAPI>,
    d3d_device: Option<ID3D11Device>,
    _dxgi_manager: Option<IMFDXGIDeviceManager>,
    gpu_nv12: Option<GpuNv12Converter>,
    output_provides_samples: bool,
    output_buf_size: u32,
    pending_need_input: bool,
    frame_index: u64,
    nv12_buf: Vec<u8>,
}

// Owned exclusively by a single video streaming thread.
unsafe impl Send for MfVideoEncoder {}

impl MfVideoEncoder {
    pub fn new(
        codec: VideoCodec,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_kbps: u32,
        pref: EncoderPreference,
        keyframe_interval_sec: u32,
    ) -> Result<Self, String> {
        if codec == VideoCodec::Jpeg {
            return Err("MfVideoEncoder only supports H.264 and H.265".into());
        }
        ensure_mf_started()?;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }

        let width = (width & !1).max(64);
        let height = (height & !1).max(64);
        let fps = fps.clamp(5, 120);
        let bitrate_kbps = bitrate_kbps.clamp(500, 50_000);
        let gop_size = fps.saturating_mul(keyframe_interval_sec.clamp(1, 10));

        let mut errors = Vec::new();

        // 1. Hardware MFTs (NVIDIA NVENC / Intel QSV / AMD AMF)
        if pref != EncoderPreference::Software {
            match Self::try_create_with_flags(
                codec,
                width,
                height,
                fps,
                bitrate_kbps,
                gop_size,
                MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0,
                true,
            ) {
                Ok(enc) => return Ok(enc),
                Err(e) => errors.push(format!("hardware: {}", e)),
            }
        }

        // 2. Software MFTs (e.g., Microsoft H.264 Video Encoder MFT)
        if pref != EncoderPreference::HardwareOnly {
            match Self::try_create_with_flags(
                codec,
                width,
                height,
                fps,
                bitrate_kbps,
                gop_size,
                MFT_ENUM_FLAG_SYNCMFT.0 | MFT_ENUM_FLAG_ASYNCMFT.0 | MFT_ENUM_FLAG_SORTANDFILTER.0,
                false,
            ) {
                Ok(enc) => return Ok(enc),
                Err(e) => errors.push(format!("software: {}", e)),
            }
        }

        Err(format!(
            "No usable {} Media Foundation encoder ({})",
            codec.as_str().to_uppercase(),
            errors.join("; ")
        ))
    }

    pub fn description(&self) -> String {
        format!(
            "{} ({}: {})",
            self.codec.as_str().to_uppercase(),
            if self.is_hardware { "HW" } else { "SW" },
            self.encoder_name
        )
    }

    pub fn d3d_device(&self) -> Option<&ID3D11Device> {
        self.d3d_device.as_ref()
    }

    #[allow(clippy::too_many_arguments)]
    fn try_create_with_flags(
        codec: VideoCodec,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_kbps: u32,
        gop_size: u32,
        enum_flags: i32,
        is_hardware: bool,
    ) -> Result<Self, String> {
        unsafe {
            let out_info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: codec.mf_subtype(),
            };
            let mut activate_ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut count: u32 = 0;
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                windows::Win32::Media::MediaFoundation::MFT_ENUM_FLAG(enum_flags),
                None,
                Some(&out_info),
                &mut activate_ptr,
                &mut count,
            )
            .map_err(|e| format!("MFTEnumEx failed: {}", e))?;

            if count == 0 || activate_ptr.is_null() {
                if !activate_ptr.is_null() {
                    CoTaskMemFree(Some(activate_ptr as *const _));
                }
                return Err("no matching MFT found".into());
            }

            let slice = std::slice::from_raw_parts_mut(activate_ptr, count as usize);
            let mut candidates: Vec<(String, IMFActivate)> = Vec::with_capacity(count as usize);
            for slot in slice.iter_mut() {
                if let Some(act) = slot.take() {
                    let name = get_activate_friendly_name(&act);
                    candidates.push((name, act));
                }
            }
            CoTaskMemFree(Some(activate_ptr as *const _));

            // Sort NVIDIA hardware encoders first when available
            candidates.sort_by_key(|(name, _)| {
                let lower = name.to_ascii_lowercase();
                if lower.contains("nvidia") {
                    0
                } else if lower.contains("intel") || lower.contains("amd") {
                    1
                } else {
                    2
                }
            });

            let mut last_err = String::from("no candidates");
            for (name, activate) in candidates {
                match Self::init_from_activate(
                    &activate,
                    name.clone(),
                    codec,
                    width,
                    height,
                    fps,
                    bitrate_kbps,
                    gop_size,
                    is_hardware,
                ) {
                    Ok(enc) => return Ok(enc),
                    Err(e) => {
                        let _ = activate.ShutdownObject();
                        last_err = format!("{} -> {}", name, e);
                    }
                }
            }
            Err(last_err)
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn init_from_activate(
        activate: &IMFActivate,
        encoder_name: String,
        codec: VideoCodec,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_kbps: u32,
        gop_size: u32,
        is_hardware: bool,
    ) -> Result<Self, String> {
        let transform: IMFTransform = activate
            .ActivateObject()
            .map_err(|e| format!("ActivateObject failed: {}", e))?;

        // Check and unlock asynchronous MFT if needed (hardware MFTs are async)
        let mut is_async = false;
        if let Ok(attrs) = transform.GetAttributes() {
            if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
                is_async = true;
                attrs
                    .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                    .map_err(|e| format!("Failed to unlock async MFT: {}", e))?;
            }
        }

        // Attach D3D11 device manager for hardware MFTs (prefers NVIDIA GPU)
        let mut d3d_device = None;
        let mut dxgi_manager = None;
        if is_hardware {
            if let Ok((dev, mgr)) = create_d3d11_device_manager() {
                let mgr_unknown: windows::core::IUnknown = mgr.cast().map_err(|e| e.to_string())?;
                let _ = transform.ProcessMessage(
                    MFT_MESSAGE_SET_D3D_MANAGER,
                    mgr_unknown.as_raw() as usize,
                );
                d3d_device = Some(dev);
                dxgi_manager = Some(mgr);
            }
        }

        let bitrate_bps = bitrate_kbps.saturating_mul(1000);

        // Configure ultra-low-latency encoding parameters via ICodecAPI
        let codec_api = transform.cast::<ICodecAPI>().ok();
        if let Some(ref api) = codec_api {
            let _ = api.SetValue(&CODECAPI_AV_LOW_LATENCY_MODE, &VARIANT::from(true));
            let _ = api.SetValue(&CODECAPI_AV_ENC_COMMON_QUALITY_VS_SPEED, &VARIANT::from(0u32));
            let _ = api.SetValue(
                &CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE,
                &VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32),
            );
            let _ = api.SetValue(
                &CODECAPI_AV_ENC_COMMON_MEAN_BIT_RATE,
                &VARIANT::from(bitrate_bps),
            );
            // Tight 1-frame VBV buffer prevents multi-frame rate-control buffering latency
            let vbv_bytes = (bitrate_bps / fps.max(1) / 8).max(32 * 1024);
            let _ = api.SetValue(&CODECAPI_AV_ENC_COMMON_BUFFER_SIZE, &VARIANT::from(vbv_bytes));
            let _ = api.SetValue(&CODECAPI_AV_ENC_MPV_GOP_SIZE, &VARIANT::from(gop_size));
            let _ = api.SetValue(&CODECAPI_AV_ENC_MPV_DEFAULT_B_PICTURE_COUNT, &VARIANT::from(0u32));
        }

        // Configure Output Media Type (H.264 or HEVC Annex-B)
        let out_type: IMFMediaType =
            MFCreateMediaType().map_err(|e| format!("MFCreateMediaType(out) failed: {}", e))?;
        out_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|e| e.to_string())?;
        out_type
            .SetGUID(&MF_MT_SUBTYPE, &codec.mf_subtype())
            .map_err(|e| e.to_string())?;
        out_type
            .SetUINT32(&MF_MT_AVG_BITRATE, bitrate_bps)
            .map_err(|e| e.to_string())?;
        out_type
            .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            .map_err(|e| e.to_string())?;
        out_type
            .SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))
            .map_err(|e| e.to_string())?;
        out_type
            .SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))
            .map_err(|e| e.to_string())?;
        let profile = match codec {
            VideoCodec::H265 => eAVEncH265VProfile_Main_420_8.0 as u32,
            _ => eAVEncH264VProfile_Main.0 as u32,
        };
        let _ = out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, profile);

        transform
            .SetOutputType(0, &out_type, 0)
            .map_err(|e| format!("SetOutputType failed: {}", e))?;

        // Configure Input Media Type (NV12)
        let in_type = find_or_create_nv12_input_type(&transform, width, height, fps)?;
        transform
            .SetInputType(0, &in_type, 0)
            .map_err(|e| format!("SetInputType(NV12) failed: {}", e))?;

        // Check output stream buffer ownership rules
        let stream_info = transform
            .GetOutputStreamInfo(0)
            .map_err(|e| format!("GetOutputStreamInfo failed: {}", e))?;
        let provides_mask =
            (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32;
        let output_provides_samples = (stream_info.dwFlags & provides_mask) != 0;
        let output_buf_size = stream_info.cbSize.max(512 * 1024);

        let event_gen = if is_async {
            Some(
                transform
                    .cast::<IMFMediaEventGenerator>()
                    .map_err(|e| format!("Query IMFMediaEventGenerator failed: {}", e))?,
            )
        } else {
            None
        };

        transform
            .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
            .map_err(|e| format!("NOTIFY_BEGIN_STREAMING failed: {}", e))?;
        transform
            .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
            .map_err(|e| format!("NOTIFY_START_OF_STREAM failed: {}", e))?;

        let nv12_len = (width as usize) * (height as usize) * 3 / 2;

        Ok(Self {
            codec,
            width,
            height,
            fps,
            is_hardware,
            is_async,
            encoder_name,
            transform,
            event_gen,
            codec_api,
            d3d_device,
            _dxgi_manager: dxgi_manager,
            gpu_nv12: None,
            output_provides_samples,
            output_buf_size,
            pending_need_input: false,
            frame_index: 0,
            nv12_buf: vec![0u8; nv12_len],
        })
    }

    /// Zero-copy GPU encoding path: converts a BGRA `ID3D11Texture2D` (on the same D3D11 device)
    /// directly to an NV12 GPU texture via `ID3D11VideoProcessor` and feeds it into NVENC via
    /// `MFCreateDXGISurfaceBuffer` without any CPU pixel readback.
    pub fn encode_d3d11_texture(
        &mut self,
        src_tex: &ID3D11Texture2D,
        src_w: u32,
        src_h: u32,
        force_keyframe: bool,
    ) -> Result<Option<EncodedFrame>, String> {
        unsafe {
            let need_init = self
                .gpu_nv12
                .as_ref()
                .map(|c| c.src_w != src_w || c.src_h != src_h)
                .unwrap_or(true);
            if need_init {
                let dev = self
                    .d3d_device
                    .as_ref()
                    .ok_or_else(|| "Encoder has no D3D11 device".to_string())?;
                self.gpu_nv12 = Some(create_gpu_nv12_converter(
                    dev,
                    src_w,
                    src_h,
                    self.width,
                    self.height,
                    self.fps,
                )?);
            }

            let conv = self.gpu_nv12.as_ref().unwrap();
            let in_view_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: 0,
                    },
                },
            };
            let mut in_view: Option<ID3D11VideoProcessorInputView> = None;
            conv.video_device
                .CreateVideoProcessorInputView(
                    src_tex,
                    &conv.enumerator,
                    &in_view_desc,
                    Some(&mut in_view),
                )
                .map_err(|e| format!("CreateVideoProcessorInputView: {}", e))?;
            let in_view = in_view.ok_or_else(|| "Null input view".to_string())?;

            let stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                OutputIndex: 0,
                InputFrameOrField: 0,
                PastFrames: 0,
                FutureFrames: 0,
                ppPastSurfaces: std::ptr::null_mut(),
                pInputSurface: std::mem::ManuallyDrop::new(Some(in_view)),
                ppFutureSurfaces: std::ptr::null_mut(),
                ppPastSurfacesRight: std::ptr::null_mut(),
                pInputSurfaceRight: std::mem::ManuallyDrop::new(None),
                ppFutureSurfacesRight: std::ptr::null_mut(),
            };
            let blt_res = conv.video_ctx.VideoProcessorBlt(
                &conv.processor,
                &conv.output_view,
                0,
                std::slice::from_ref(&stream),
            );
            let _ = std::mem::ManuallyDrop::into_inner(stream.pInputSurface);
            let _ = std::mem::ManuallyDrop::into_inner(stream.pInputSurfaceRight);
            blt_res.map_err(|e| format!("VideoProcessorBlt(BGRA->NV12): {}", e))?;
            // Flush D3D11 immediate context so NVENC sees the completed NV12 surface immediately
            conv.imm_ctx.Flush();

            let buffer = MFCreateDXGISurfaceBuffer(
                &ID3D11Texture2D::IID,
                &conv.nv12_tex,
                0,
                false,
            )
            .map_err(|e| format!("MFCreateDXGISurfaceBuffer: {}", e))?;
            if let Ok(buf2d) = buffer.cast::<IMF2DBuffer>() {
                if let Ok(contig_len) = buf2d.GetContiguousLength() {
                    let _ = buffer.SetCurrentLength(contig_len);
                }
            }

            let sample = MFCreateSample().map_err(|e| format!("MFCreateSample: {}", e))?;
            sample
                .AddBuffer(&buffer)
                .map_err(|e| format!("AddBuffer(DXGI): {}", e))?;

            let frame_dur = (10_000_000i64) / (self.fps.max(1) as i64);
            let sample_time = (self.frame_index as i64) * frame_dur;
            let _ = sample.SetSampleTime(sample_time);
            let _ = sample.SetSampleDuration(frame_dur);

            if force_keyframe || self.frame_index == 0 {
                if let Some(ref api) = self.codec_api {
                    let _ = api.SetValue(&CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME, &VARIANT::from(1u32));
                }
            }
            self.frame_index = self.frame_index.wrapping_add(1);

            if self.is_async {
                self.encode_async(&sample)
            } else {
                self.encode_sync(&sample)
            }
        }
    }

    /// Encodes a top-down BGRA frame (scaling to encoder dimensions if needed).
    /// Returns `Ok(Some(EncodedFrame))` when a compressed Annex-B frame is ready.
    pub fn encode_bgra(
        &mut self,
        bgra: &[u8],
        src_w: u32,
        src_h: u32,
        force_keyframe: bool,
    ) -> Result<Option<EncodedFrame>, String> {
        bgra_to_nv12(
            bgra,
            src_w as usize,
            src_h as usize,
            self.width as usize,
            self.height as usize,
            &mut self.nv12_buf,
        );

        unsafe {
            if force_keyframe || self.frame_index == 0 {
                if let Some(ref api) = self.codec_api {
                    let _ = api.SetValue(&CODECAPI_AV_ENC_VIDEO_FORCE_KEY_FRAME, &VARIANT::from(1u32));
                }
            }

            let sample = self.create_input_sample()?;
            self.frame_index = self.frame_index.wrapping_add(1);

            if self.is_async {
                self.encode_async(&sample)
            } else {
                self.encode_sync(&sample)
            }
        }
    }

    unsafe fn create_input_sample(&self) -> Result<IMFSample, String> {
        let len = self.nv12_buf.len() as u32;
        let buffer = MFCreateMemoryBuffer(len)
            .map_err(|e| format!("MFCreateMemoryBuffer failed: {}", e))?;

        let mut dst_ptr: *mut u8 = std::ptr::null_mut();
        buffer
            .Lock(&mut dst_ptr, None, None)
            .map_err(|e| format!("IMFMediaBuffer::Lock failed: {}", e))?;
        std::ptr::copy_nonoverlapping(self.nv12_buf.as_ptr(), dst_ptr, self.nv12_buf.len());
        buffer
            .Unlock()
            .map_err(|e| format!("IMFMediaBuffer::Unlock failed: {}", e))?;
        buffer
            .SetCurrentLength(len)
            .map_err(|e| format!("SetCurrentLength failed: {}", e))?;

        let sample = MFCreateSample().map_err(|e| format!("MFCreateSample failed: {}", e))?;
        sample
            .AddBuffer(&buffer)
            .map_err(|e| format!("AddBuffer failed: {}", e))?;

        let frame_dur = (10_000_000i64) / (self.fps.max(1) as i64);
        let sample_time = (self.frame_index as i64) * frame_dur;
        let _ = sample.SetSampleTime(sample_time);
        let _ = sample.SetSampleDuration(frame_dur);

        Ok(sample)
    }

    unsafe fn encode_async(&mut self, sample: &IMFSample) -> Result<Option<EncodedFrame>, String> {
        let mut input_sent = false;
        if self.pending_need_input {
            self.transform
                .ProcessInput(0, sample, 0)
                .map_err(|e| format!("Async ProcessInput failed: {}", e))?;
            self.pending_need_input = false;
            input_sent = true;
        }

        // Wait for METransformNeedInput / METransformHaveOutput events
        for _ in 0..16 {
            let ev = {
                let Some(ref eg) = self.event_gen else {
                    return Err("Missing IMFMediaEventGenerator".into());
                };
                eg.GetEvent(windows::Win32::Media::MediaFoundation::MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0))
                    .map_err(|e| format!("GetEvent failed: {}", e))?
            };
            let ev_type = ev
                .GetType()
                .map_err(|e| format!("IMFMediaEvent::GetType failed: {}", e))?;

            if ev_type == METransformNeedInput.0 as u32 {
                if !input_sent {
                    self.transform
                        .ProcessInput(0, sample, 0)
                        .map_err(|e| format!("Async ProcessInput failed: {}", e))?;
                    input_sent = true;
                } else {
                    // MFT wants another frame before producing output (warmup)
                    self.pending_need_input = true;
                    return Ok(None);
                }
            } else if ev_type == METransformHaveOutput.0 as u32 {
                if let Some(frame) = self.pull_output_sample()? {
                    return Ok(Some(frame));
                }
            }
        }
        Ok(None)
    }

    unsafe fn encode_sync(&mut self, sample: &IMFSample) -> Result<Option<EncodedFrame>, String> {
        self.transform
            .ProcessInput(0, sample, 0)
            .map_err(|e| format!("Sync ProcessInput failed: {}", e))?;
        self.pull_output_sample()
    }

    unsafe fn pull_output_sample(&mut self) -> Result<Option<EncodedFrame>, String> {
        let alloc_sample = if self.output_provides_samples {
            None
        } else {
            let s = MFCreateSample().map_err(|e| format!("MFCreateSample(out) failed: {}", e))?;
            let b = MFCreateMemoryBuffer(self.output_buf_size)
                .map_err(|e| format!("MFCreateMemoryBuffer(out) failed: {}", e))?;
            s.AddBuffer(&b).map_err(|e| e.to_string())?;
            Some(s)
        };

        let mut out_buf = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: std::mem::ManuallyDrop::new(alloc_sample),
            dwStatus: 0,
            pEvents: std::mem::ManuallyDrop::new(None),
        };
        let mut status: u32 = 0;

        let res = self
            .transform
            .ProcessOutput(0, std::slice::from_mut(&mut out_buf), &mut status);

        let returned_sample = std::mem::ManuallyDrop::into_inner(out_buf.pSample);
        let _returned_events = std::mem::ManuallyDrop::into_inner(out_buf.pEvents);

        match res {
            Ok(()) => {
                let Some(out_sample) = returned_sample else {
                    return Ok(None);
                };
                let is_keyframe = out_sample
                    .GetUINT32(&MFSampleExtension_CleanPoint)
                    .unwrap_or(0)
                    != 0;

                let contig = out_sample
                    .ConvertToContiguousBuffer()
                    .map_err(|e| format!("ConvertToContiguousBuffer failed: {}", e))?;

                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut cur_len: u32 = 0;
                contig
                    .Lock(&mut ptr, None, Some(&mut cur_len))
                    .map_err(|e| format!("Output buffer Lock failed: {}", e))?;
                let data = if cur_len > 0 && !ptr.is_null() {
                    std::slice::from_raw_parts(ptr, cur_len as usize).to_vec()
                } else {
                    Vec::new()
                };
                let _ = contig.Unlock();

                if data.is_empty() {
                    return Ok(None);
                }

                Ok(Some(EncodedFrame {
                    codec: self.codec,
                    width: self.width as u16,
                    height: self.height as u16,
                    is_keyframe,
                    data,
                }))
            }
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                if let Ok(new_type) = self.transform.GetOutputAvailableType(0, 0) {
                    let _ = self.transform.SetOutputType(0, &new_type, 0);
                }
                if let Ok(si) = self.transform.GetOutputStreamInfo(0) {
                    let mask = (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0
                        | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0)
                        as u32;
                    self.output_provides_samples = (si.dwFlags & mask) != 0;
                    self.output_buf_size = si.cbSize.max(512 * 1024);
                }
                Ok(None)
            }
            Err(e) => Err(format!("ProcessOutput failed: {}", e)),
        }
    }
}

impl Drop for MfVideoEncoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
        }
    }
}

fn pack_u64(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | (lo as u64)
}

unsafe fn get_activate_friendly_name(activate: &IMFActivate) -> String {
    let mut ptr = PWSTR::null();
    let mut len: u32 = 0;
    if activate
        .GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut ptr, &mut len)
        .is_ok()
        && !ptr.is_null()
    {
        let s = ptr.to_string().unwrap_or_else(|_| "Unknown MFT".into());
        CoTaskMemFree(Some(ptr.0 as *const _));
        return s;
    }
    "Unknown MFT".into()
}

unsafe fn find_or_create_nv12_input_type(
    transform: &IMFTransform,
    width: u32,
    height: u32,
    fps: u32,
) -> Result<IMFMediaType, String> {
    // Check if the MFT advertises an NV12 template input type first
    for idx in 0..16 {
        let Ok(candidate) = transform.GetInputAvailableType(0, idx) else {
            break;
        };
        if let Ok(sub) = candidate.GetGUID(&MF_MT_SUBTYPE) {
            if sub == MFVideoFormat_NV12 {
                let _ = candidate.SetUINT32(
                    &MF_MT_INTERLACE_MODE,
                    MFVideoInterlace_Progressive.0 as u32,
                );
                let _ = candidate.SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height));
                let _ = candidate.SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1));
                return Ok(candidate);
            }
        }
    }

    let in_type = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType(in) failed: {}", e))?;
    in_type
        .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
        .map_err(|e| e.to_string())?;
    in_type
        .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
        .map_err(|e| e.to_string())?;
    in_type
        .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
        .map_err(|e| e.to_string())?;
    in_type
        .SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width, height))
        .map_err(|e| e.to_string())?;
    in_type
        .SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))
        .map_err(|e| e.to_string())?;
    Ok(in_type)
}

unsafe fn create_d3d11_device_manager() -> Result<(ID3D11Device, IMFDXGIDeviceManager), String> {
    let factory: IDXGIFactory1 =
        CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1 failed: {}", e))?;

    // Prefer NVIDIA adapter (VendorId 0x10DE), otherwise first non-software adapter
    let mut best_adapter: Option<IDXGIAdapter1> = None;
    let mut idx = 0u32;
    while let Ok(adapter) = factory.EnumAdapters1(idx) {
        idx += 1;
        if let Ok(desc) = adapter.GetDesc1() {
            // Skip Microsoft Basic Render Driver (DXGI_ADAPTER_FLAG_SOFTWARE = 2)
            if (desc.Flags & 2) != 0 {
                continue;
            }
            if desc.VendorId == 0x10DE {
                best_adapter = Some(adapter);
                break;
            }
            if best_adapter.is_none() {
                best_adapter = Some(adapter);
            }
        }
    }

    let adapter_ref = best_adapter
        .as_ref()
        .ok_or_else(|| "No hardware DXGI adapter found".to_string())?;

    let feature_levels = [D3D_FEATURE_LEVEL_11_0];
    let mut device: Option<ID3D11Device> = None;
    D3D11CreateDevice(
        adapter_ref,
        D3D_DRIVER_TYPE_UNKNOWN,
        None,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        Some(&feature_levels),
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        None,
    )
    .map_err(|e| format!("D3D11CreateDevice failed: {}", e))?;

    let device = device.ok_or_else(|| "D3D11CreateDevice returned null device".to_string())?;
    if let Ok(mt) = device.cast::<ID3D11Multithread>() {
        let _ = mt.SetMultithreadProtected(true);
    }

    let mut reset_token: u32 = 0;
    let mut manager: Option<IMFDXGIDeviceManager> = None;
    MFCreateDXGIDeviceManager(&mut reset_token, &mut manager)
        .map_err(|e| format!("MFCreateDXGIDeviceManager failed: {}", e))?;
    let manager = manager.ok_or_else(|| "MFCreateDXGIDeviceManager returned null".to_string())?;
    manager
        .ResetDevice(&device, reset_token)
        .map_err(|e| format!("IMFDXGIDeviceManager::ResetDevice failed: {}", e))?;

    Ok((device, manager))
}

unsafe fn create_gpu_nv12_converter(
    device: &ID3D11Device,
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    fps: u32,
) -> Result<GpuNv12Converter, String> {
    let video_device: ID3D11VideoDevice = device
        .cast()
        .map_err(|e| format!("Cast ID3D11VideoDevice: {}", e))?;
    let imm_ctx = device
        .GetImmediateContext()
        .map_err(|e| format!("GetImmediateContext: {}", e))?;
    let video_ctx: ID3D11VideoContext = imm_ctx
        .cast()
        .map_err(|e| format!("Cast ID3D11VideoContext: {}", e))?;

    let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: DXGI_RATIONAL {
            Numerator: fps,
            Denominator: 1,
        },
        InputWidth: src_w,
        InputHeight: src_h,
        OutputFrameRate: DXGI_RATIONAL {
            Numerator: fps,
            Denominator: 1,
        },
        OutputWidth: dst_w,
        OutputHeight: dst_h,
        Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
    };
    let enumerator = video_device
        .CreateVideoProcessorEnumerator(&content_desc)
        .map_err(|e| format!("CreateVideoProcessorEnumerator: {}", e))?;
    let processor = video_device
        .CreateVideoProcessor(&enumerator, 0)
        .map_err(|e| format!("CreateVideoProcessor: {}", e))?;

    // Explicitly configure RGB full-range input -> YCbCr BT.709 limited-range NV12 output
    let in_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
        _bitfield: 0, // Usage=0 (playback), RGB_Range=0 (Full 0-255), YCbCr_Matrix=0
    };
    let out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
        _bitfield: (1 << 2) | (1 << 4), // YCbCr_Matrix=1 (BT.709), Nominal_Range=1 (16-235)
    };
    video_ctx.VideoProcessorSetStreamColorSpace(&processor, 0, &in_cs);
    video_ctx.VideoProcessorSetOutputColorSpace(&processor, &out_cs);

    let nv12_desc = D3D11_TEXTURE2D_DESC {
        Width: dst_w,
        Height: dst_h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut nv12_tex: Option<ID3D11Texture2D> = None;
    device
        .CreateTexture2D(&nv12_desc, None, Some(&mut nv12_tex))
        .map_err(|e| format!("CreateTexture2D(NV12): {}", e))?;
    let nv12_tex = nv12_tex.ok_or_else(|| "CreateTexture2D(NV12) returned null".to_string())?;

    let out_view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
        },
    };
    let mut output_view: Option<ID3D11VideoProcessorOutputView> = None;
    video_device
        .CreateVideoProcessorOutputView(
            &nv12_tex,
            &enumerator,
            &out_view_desc,
            Some(&mut output_view),
        )
        .map_err(|e| format!("CreateVideoProcessorOutputView: {}", e))?;
    let output_view = output_view.ok_or_else(|| "Null output view".to_string())?;

    Ok(GpuNv12Converter {
        src_w,
        src_h,
        imm_ctx,
        video_device,
        video_ctx,
        enumerator,
        processor,
        nv12_tex,
        output_view,
    })
}

/// Converts top-down BGRA32 pixels into NV12 (Y plane followed by interleaved UV plane),
/// with optional nearest-neighbor scaling when `(src_w, src_h) != (dst_w, dst_h)`.
pub fn bgra_to_nv12(
    bgra: &[u8],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
    nv12: &mut Vec<u8>,
) {
    let y_plane_len = dst_w * dst_h;
    let total_len = y_plane_len + y_plane_len / 2;
    if nv12.len() != total_len {
        nv12.resize(total_len, 128);
    }
    let (y_plane, uv_plane) = nv12.split_at_mut(y_plane_len);
    let src_stride = src_w * 4;

    if src_w == dst_w && src_h == dst_h {
        for y in 0..dst_h {
            let src_row = &bgra[y * src_stride..(y + 1) * src_stride];
            let y_row = &mut y_plane[y * dst_w..(y + 1) * dst_w];
            for x in 0..dst_w {
                let off = x * 4;
                let b = src_row[off] as i32;
                let g = src_row[off + 1] as i32;
                let r = src_row[off + 2] as i32;
                y_row[x] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(0, 255) as u8;
            }
            if (y & 1) == 0 && y + 1 < dst_h {
                let uv_row = &mut uv_plane[(y / 2) * dst_w..(y / 2 + 1) * dst_w];
                let src_row2 = &bgra[(y + 1) * src_stride..(y + 2) * src_stride];
                let mut x = 0;
                while x + 1 < dst_w {
                    let o0 = x * 4;
                    let o1 = (x + 1) * 4;
                    let b = (src_row[o0] as i32
                        + src_row[o1] as i32
                        + src_row2[o0] as i32
                        + src_row2[o1] as i32)
                        >> 2;
                    let g = (src_row[o0 + 1] as i32
                        + src_row[o1 + 1] as i32
                        + src_row2[o0 + 1] as i32
                        + src_row2[o1 + 1] as i32)
                        >> 2;
                    let r = (src_row[o0 + 2] as i32
                        + src_row[o1 + 2] as i32
                        + src_row2[o0 + 2] as i32
                        + src_row2[o1 + 2] as i32)
                        >> 2;
                    let u = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
                    let v = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
                    uv_row[x] = u;
                    uv_row[x + 1] = v;
                    x += 2;
                }
            }
        }
    } else {
        let x_step = (src_w as f32) / (dst_w as f32);
        let y_step = (src_h as f32) / (dst_h as f32);
        for oy in 0..dst_h {
            let sy = ((oy as f32 * y_step) as usize).min(src_h.saturating_sub(1));
            let row_off = sy * src_stride;
            let y_row = &mut y_plane[oy * dst_w..(oy + 1) * dst_w];
            let is_uv_row = (oy & 1) == 0 && oy + 1 < dst_h;
            let uv_off = (oy / 2) * dst_w;
            for ox in 0..dst_w {
                let sx = ((ox as f32 * x_step) as usize).min(src_w.saturating_sub(1));
                let off = row_off + sx * 4;
                let b = bgra[off] as i32;
                let g = bgra[off + 1] as i32;
                let r = bgra[off + 2] as i32;
                y_row[ox] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(0, 255) as u8;
                if is_uv_row && (ox & 1) == 0 && ox + 1 < dst_w {
                    uv_plane[uv_off + ox] =
                        (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
                    uv_plane[uv_off + ox + 1] =
                        (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mf_h264_and_h265_encode_smoke() {
        let w = 640u32;
        let h = 360u32;
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for (i, px) in bgra.chunks_exact_mut(4).enumerate() {
            px[0] = (i % 255) as u8;
            px[1] = 140;
            px[2] = 60;
            px[3] = 255;
        }

        for codec in [VideoCodec::H264, VideoCodec::H265] {
            let mut enc = MfVideoEncoder::new(codec, w, h, 30, 2000, EncoderPreference::Auto, 2)
                .unwrap_or_else(|e| panic!("{} encoder init failed: {}", codec.as_str(), e));
            println!("Initialized: {}", enc.description());
            let mut got_frames = 0usize;
            let mut total_bytes = 0usize;
            for i in 0..8 {
                if let Some(frame) = enc.encode_bgra(&bgra, w, h, i == 0).unwrap() {
                    assert_eq!(frame.codec, codec);
                    assert!(!frame.data.is_empty());
                    total_bytes += frame.data.len();
                    got_frames += 1;
                }
            }
            println!(
                "{}: encoded {} frames, total {} bytes",
                enc.description(),
                got_frames,
                total_bytes
            );
            assert!(got_frames > 0, "{} produced 0 frames", codec.as_str());
        }
    }
}
