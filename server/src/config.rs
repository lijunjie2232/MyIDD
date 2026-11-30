use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub host_name: String,
    pub listen_port: u16,
    pub discovery_port: u16,
    pub pin: String,
    pub display: DisplayConfig,
    pub stream: StreamConfig,
    pub input: InputConfig,
    pub service: ServiceConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayConfig {
    /// When true, takes full exclusive control of the remote PC via the MyIDD Virtual Display Driver:
    /// plugs MyIDD always_on, targets MyIDD exclusively, detaches physical monitors ("only"),
    /// and ensures mouse + keyboard input are enabled.
    pub full_idd_control: bool,
    /// "auto_when_headless" | "always_on" | "on_connect" | "disabled"
    pub virtual_display_mode: String,
    /// "auto" (virtual if active, else primary) | "virtual" | "\\.\DISPLAY1" etc.
    pub target_monitor: String,
    /// Multi-screen role for the virtual display:
    /// "secondary" (default sub screen) | "primary" | "only" | "mirror"
    pub monitor_role: String,
    /// Position of the virtual display when monitor_role == "secondary":
    /// "right" (default) | "left" | "top" | "bottom"
    pub monitor_position: String,
    /// "native" | "1280x720" | "1600x900" | "1920x1080" | "2560x1440" | "3840x2160"
    pub resolution: String,
    /// 30 | 60 | 120
    pub refresh_rate: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamConfig {
    /// Video codec: "h264" (default) | "h265" | "jpeg"
    pub codec: String,
    /// Encoder backend preference: "auto" (HW -> SW) | "hardware_only" | "software"
    pub encoder_preference: String,
    /// Target bitrate in kbps for H.264 / H.265 (500..=50000)
    pub bitrate_kbps: u32,
    /// Keyframe (IDR) interval in seconds (1..=10)
    pub keyframe_interval_sec: u32,
    /// Target frames per second (5..=120)
    pub fps: u32,
    /// JPEG quality (25..=98)
    pub quality: u8,
    /// Downscale factor (0.25..=1.0)
    pub scale: f32,
    /// Draw the Windows mouse cursor onto captured frames
    pub capture_cursor: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct InputConfig {
    pub allow_mouse: bool,
    pub allow_keyboard: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceConfig {
    pub auto_start_on_boot: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        let host_name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "MyIDD-Host".to_string());
        Self {
            host_name,
            listen_port: 19800,
            discovery_port: 19801,
            pin: String::new(),
            display: DisplayConfig::default(),
            stream: StreamConfig::default(),
            input: InputConfig::default(),
            service: ServiceConfig::default(),
        }
    }
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            full_idd_control: false,
            virtual_display_mode: "auto_when_headless".to_string(),
            target_monitor: "auto".to_string(),
            // Default to sub-screen when multiple screens exist
            monitor_role: "secondary".to_string(),
            monitor_position: "right".to_string(),
            resolution: "1920x1080".to_string(),
            refresh_rate: 60,
        }
    }
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            codec: "h264".to_string(),
            encoder_preference: "auto".to_string(),
            bitrate_kbps: 4000,
            keyframe_interval_sec: 2,
            fps: 60,
            quality: 75,
            scale: 1.0,
            capture_cursor: true,
        }
    }
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            allow_mouse: true,
            allow_keyboard: true,
        }
    }
}

impl Default for ServiceConfig {
    fn default() -> Self {
        Self {
            auto_start_on_boot: true,
        }
    }
}

impl ServerConfig {
    pub fn sanitize(&mut self) {
        if self.listen_port == 0 {
            self.listen_port = 19800;
        }
        if self.discovery_port == 0 {
            self.discovery_port = 19801;
        }
        self.stream.codec = match self.stream.codec.trim().to_ascii_lowercase().as_str() {
            "h265" | "hevc" => "h265".to_string(),
            "jpeg" | "jpg" => "jpeg".to_string(),
            _ => "h264".to_string(),
        };
        self.stream.encoder_preference = match self
            .stream
            .encoder_preference
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "hardware_only" | "hw" => "hardware_only".to_string(),
            "software" | "sw" => "software".to_string(),
            _ => "auto".to_string(),
        };
        self.stream.bitrate_kbps = self.stream.bitrate_kbps.clamp(500, 50_000);
        self.stream.keyframe_interval_sec = self.stream.keyframe_interval_sec.clamp(1, 10);
        self.stream.fps = self.stream.fps.clamp(5, 120);
        self.stream.quality = self.stream.quality.clamp(25, 98);
        self.stream.scale = self.stream.scale.clamp(0.25, 1.0);
        if ![30, 60, 90, 120, 144].contains(&self.display.refresh_rate) {
            self.display.refresh_rate = 60;
        }
        if self.display.full_idd_control {
            self.display.virtual_display_mode = "always_on".to_string();
            self.display.target_monitor = "virtual".to_string();
            self.display.monitor_role = "only".to_string();
            self.input.allow_mouse = true;
            self.input.allow_keyboard = true;
        }
    }

    pub fn parse_resolution(&self) -> Option<(u32, u32)> {
        if self.display.resolution.eq_ignore_ascii_case("native") {
            return None;
        }
        let mut parts = self.display.resolution.split('x');
        let w = parts.next()?.trim().parse::<u32>().ok()?;
        let h = parts.next()?.trim().parse::<u32>().ok()?;
        if w >= 640 && h >= 480 && w <= 7680 && h <= 4320 {
            Some((w, h))
        } else {
            None
        }
    }

    pub fn default_config_path() -> PathBuf {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                return dir.join("config.json");
            }
        }
        PathBuf::from("config.json")
    }

    pub fn load_or_create(path: &Path) -> Self {
        if let Ok(text) = fs::read_to_string(path) {
            if let Ok(mut cfg) = serde_json::from_str::<ServerConfig>(&text) {
                cfg.sanitize();
                return cfg;
            }
        }
        let mut cfg = ServerConfig::default();
        cfg.sanitize();
        let _ = cfg.save(path);
        cfg
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, json).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_sanitize() {
        let mut cfg = ServerConfig::default();
        assert_eq!(cfg.display.monitor_role, "secondary");
        assert_eq!(cfg.display.monitor_position, "right");
        assert_eq!(cfg.display.virtual_display_mode, "auto_when_headless");

        cfg.listen_port = 0;
        cfg.discovery_port = 0;
        cfg.stream.fps = 500;
        cfg.stream.quality = 1;
        cfg.stream.scale = 5.0;
        cfg.display.refresh_rate = 75;
        cfg.sanitize();

        assert_eq!(cfg.listen_port, 19800);
        assert_eq!(cfg.discovery_port, 19801);
        assert_eq!(cfg.stream.fps, 120);
        assert_eq!(cfg.stream.quality, 25);
        assert_eq!(cfg.stream.scale, 1.0);
        assert_eq!(cfg.display.refresh_rate, 60);
    }

    #[test]
    fn parse_resolution_variants() {
        let mut cfg = ServerConfig::default();
        cfg.display.resolution = "1920x1080".into();
        assert_eq!(cfg.parse_resolution(), Some((1920, 1080)));
        cfg.display.resolution = "native".into();
        assert_eq!(cfg.parse_resolution(), None);
        cfg.display.resolution = "100x100".into();
        assert_eq!(cfg.parse_resolution(), None);
        cfg.display.resolution = "bad".into();
        assert_eq!(cfg.parse_resolution(), None);
    }
}
