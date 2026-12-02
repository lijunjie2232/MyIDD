use crate::capture::ScreenCapturer;
use crate::config::ServerConfig;
use crate::display::{self, MonitorInfo};
use crate::dxgi_capture::{DxgiCaptureStatus, DxgiCapturer};
use crate::encoder::{EncoderPreference, MfVideoEncoder, VideoCodec};
use crate::idd_capture::{IddCaptureStatus, IddSharedCapturer};
use crate::idd_control::{self, IddDriverStatus};
use crate::input;
use crate::protocol::{
    self, DISCOVERY_MAGIC, MSG_CONFIG_STATE, MSG_DRIVER_ACTION, MSG_FRAME_ACK, MSG_GET_CONFIG,
    MSG_HELLO, MSG_KEY_EVENT, MSG_MOUSE_EVENT, MSG_PING, MSG_PONG, MSG_UPDATE_CONFIG,
    MSG_VIDEO_FRAME, MSG_VIDEO_FRAME_V2, MSG_WELCOME,
};
use serde::{Deserialize, Serialize};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::System::Console::{
    SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_C_EVENT, CTRL_LOGOFF_EVENT,
    CTRL_SHUTDOWN_EVENT,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PeekMessageW, MSG, PM_REMOVE, WM_HOTKEY,
};

static CONSOLE_STOP: OnceLock<Arc<AtomicBool>> = OnceLock::new();
static CLEANUP_DONE: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> i32 {
    match ctrl_type {
        CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT
        | CTRL_SHUTDOWN_EVENT => {
            if let Some(flag) = CONSOLE_STOP.get() {
                flag.store(true, Ordering::SeqCst);
            }
            // Give the main loop up to 4 seconds to unplug virtual displays & recover monitors
            for _ in 0..80 {
                if CLEANUP_DONE.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            1
        }
        _ => 0,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct HostStatus {
    pub monitors: Vec<MonitorInfo>,
    pub active_monitor: Option<MonitorInfo>,
    pub idd: IddDriverStatus,
    pub running_as_service: bool,
    pub active_encoder: String,
}

#[derive(Deserialize)]
struct HelloMsg {
    #[serde(default)]
    pin: String,
    #[serde(default)]
    client_name: String,
    #[serde(default)]
    supported_codecs: Vec<String>,
    #[serde(default)]
    flow_control: bool,
}

#[derive(Serialize)]
struct WelcomeMsg {
    ok: bool,
    error: Option<String>,
    config: ServerConfig,
    status: HostStatus,
}

#[derive(Serialize)]
struct ConfigStateMsg {
    ok: bool,
    error: Option<String>,
    config: ServerConfig,
    status: HostStatus,
}

#[derive(Deserialize)]
struct DriverActionMsg {
    action: String,
    #[serde(default)]
    resolution: Option<String>,
    #[serde(default)]
    refresh_rate: Option<u32>,
}

#[derive(Serialize)]
struct DiscoveryReply {
    host_name: String,
    port: u16,
    pin_required: bool,
    idd_connected: bool,
    monitors: usize,
}

pub struct SharedState {
    pub config: RwLock<ServerConfig>,
    pub config_path: PathBuf,
    pub running_as_service: bool,
    pub shutdown: AtomicBool,
    pub active_clients: AtomicUsize,
    pub display_generation: AtomicU64,
    pub display_op_lock: Mutex<()>,
    pub active_encoder: RwLock<String>,
}

impl SharedState {
    pub fn snapshot_status(&self) -> HostStatus {
        let cfg = self.config.read().unwrap().clone();
        let monitors = display::enumerate_monitors();
        let active_monitor = display::resolve_target_monitor(&monitors, &cfg);
        let idd = idd_control::query_status();
        let active_encoder = self.active_encoder.read().unwrap().clone();
        HostStatus {
            monitors,
            active_monitor,
            idd,
            running_as_service: self.running_as_service,
            active_encoder,
        }
    }
}

pub fn run_server(
    config_path: PathBuf,
    port_override: Option<u16>,
    running_as_service: bool,
    external_stop: Option<Arc<AtomicBool>>,
) -> Result<(), String> {
    let mut cfg = ServerConfig::load_or_create(&config_path);
    if let Some(p) = port_override {
        cfg.listen_port = p;
    }
    cfg.sanitize();
    let _ = cfg.save(&config_path);

    // Apply initial display / virtual monitor policy
    if let Err(e) = display::apply_display_config(&cfg, false, true) {
        eprintln!("[display] initial apply note: {}", e);
    }

    let listen_port = cfg.listen_port;
    let discovery_port = cfg.discovery_port;

    let state = Arc::new(SharedState {
        config: RwLock::new(cfg),
        config_path,
        running_as_service,
        shutdown: AtomicBool::new(false),
        active_clients: AtomicUsize::new(0),
        display_generation: AtomicU64::new(0),
        display_op_lock: Mutex::new(()),
        active_encoder: RwLock::new("Idle".into()),
    });

    let console_stop = if !running_as_service {
        let flag = Arc::new(AtomicBool::new(false));
        let _ = CONSOLE_STOP.set(Arc::clone(&flag));
        CLEANUP_DONE.store(false, Ordering::SeqCst);
        unsafe {
            SetConsoleCtrlHandler(Some(console_ctrl_handler), 1);
        }
        Some(flag)
    } else {
        None
    };

    // Start UDP LAN discovery beacon responder
    let disc_state = Arc::clone(&state);
    std::thread::spawn(move || run_discovery_responder(disc_state, discovery_port));

    // Start dynamic physical-monitor hotplug watcher
    let watch_state = Arc::clone(&state);
    let watcher_handle = std::thread::spawn(move || run_display_watcher(watch_state));

    // Start local emergency display-recovery hotkey listener (Ctrl+Alt+Shift+R)
    let hotkey_state = Arc::clone(&state);
    let hotkey_handle = std::thread::spawn(move || run_emergency_hotkey_listener(hotkey_state));

    let bind_addr = format!("0.0.0.0:{}", listen_port);
    let listener = TcpListener::bind(&bind_addr)
        .map_err(|e| format!("Failed to bind TCP {}: {}", bind_addr, e))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("Failed to set nonblocking: {}", e))?;

    println!("====================================================");
    println!("  MyIDD Host Server listening on {}", bind_addr);
    println!("  UDP LAN Discovery on port {}", discovery_port);
    println!("  Config: {}", state.config_path.display());
    println!("  Emergency Physical Display Recovery: Ctrl+Alt+Shift+R");
    println!(
        "  Mode: {}",
        if running_as_service {
            "Windows Service Agent"
        } else {
            "Console (Direct)"
        }
    );
    println!("====================================================");

    let monitors = display::enumerate_monitors();
    for m in &monitors {
        println!(
            "  Monitor: {} ({}) {}x{}@{}Hz at ({},{}) [primary={}, virtual={}]",
            m.device_name,
            m.adapter_name,
            m.width,
            m.height,
            m.refresh_hz,
            m.x,
            m.y,
            m.is_primary,
            m.is_virtual
        );
    }

    loop {
        if state.shutdown.load(Ordering::Relaxed)
            || external_stop
                .as_ref()
                .map(|s| s.load(Ordering::Relaxed))
                .unwrap_or(false)
            || console_stop
                .as_ref()
                .map(|s| s.load(Ordering::Relaxed))
                .unwrap_or(false)
        {
            break;
        }

        match listener.accept() {
            Ok((stream, peer)) => {
                println!("[net] Client connected from {}", peer);
                let client_state = Arc::clone(&state);
                std::thread::spawn(move || handle_client(stream, peer.to_string(), client_state));
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                eprintln!("[net] Accept error: {}", e);
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }

    state.shutdown.store(true, Ordering::SeqCst);
    println!("[server] Shutting down...");
    let _ = watcher_handle.join();
    let _ = hotkey_handle.join();
    display::restore_displays_on_shutdown();
    CLEANUP_DONE.store(true, Ordering::SeqCst);
    println!("[server] Shutdown complete.");
    Ok(())
}

fn run_emergency_hotkey_listener(state: Arc<SharedState>) {
    const HOTKEY_ID: i32 = 1;
    crate::capture::attach_to_input_desktop();

    unsafe {
        let registered = RegisterHotKey(
            std::ptr::null_mut(),
            HOTKEY_ID,
            MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
            b'R' as u32,
        ) != 0;
        if !registered {
            return;
        }

        let mut msg: MSG = std::mem::zeroed();
        while !state.shutdown.load(Ordering::Relaxed) {
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_HOTKEY && msg.wParam as i32 == HOTKEY_ID {
                    println!("[hotkey] Emergency display recovery triggered (Ctrl+Alt+Shift+R)!");
                    let _op_guard = state.display_op_lock.lock().unwrap();
                    let mut updated = state.config.read().unwrap().clone();
                    updated.display.full_idd_control = false;
                    if updated.display.monitor_role == "only" {
                        updated.display.monitor_role = "secondary".into();
                    }
                    if updated.display.target_monitor.eq_ignore_ascii_case("virtual") {
                        updated.display.target_monitor = "auto".into();
                    }
                    updated.display.virtual_display_mode = "auto_when_headless".into();
                    updated.sanitize();
                    let _ = updated.save(&state.config_path);
                    *state.config.write().unwrap() = updated;

                    match display::unplug_virtual_and_recover_physical() {
                        Ok(phys) => println!(
                            "[hotkey] Emergency recovery complete (active physical monitors: {}).",
                            phys
                        ),
                        Err(e) => {
                            eprintln!("[hotkey] Unplug note: {}; forcing physical recovery...", e);
                            let _ = display::recover_detached_physical_monitors(true);
                        }
                    }
                    state.display_generation.fetch_add(1, Ordering::SeqCst);
                }
            }
            std::thread::sleep(Duration::from_millis(80));
        }

        UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ID);
    }
}

fn run_display_watcher(state: Arc<SharedState>) {
    crate::capture::attach_to_input_desktop();
    let initial_monitors = display::enumerate_monitors();
    let mut last_phys_count = display::physical_monitor_count(&initial_monitors);
    let mut last_sig = display::monitor_topology_signature(&initial_monitors);
    let mut last_gen = state.display_generation.load(Ordering::SeqCst);

    while !state.shutdown.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(500));
        if state.shutdown.load(Ordering::Relaxed) {
            break;
        }

        // Serialize with explicit client display actions (unplug_virtual, recover_physical, etc.)
        let Ok(_op_guard) = state.display_op_lock.try_lock() else {
            continue;
        };

        crate::capture::attach_to_input_desktop();
        let monitors = display::enumerate_monitors();
        let phys_count = display::physical_monitor_count(&monitors);
        let sig = display::monitor_topology_signature(&monitors);
        let cur_gen = state.display_generation.load(Ordering::SeqCst);

        // If an explicit user action just changed displays, sync our baseline without reverting it.
        if cur_gen != last_gen {
            last_gen = cur_gen;
            last_phys_count = phys_count;
            last_sig = sig;
            continue;
        }

        let cfg = state.config.read().unwrap().clone();
        let has_clients = state.active_clients.load(Ordering::Relaxed) > 0;

        let mut changed = false;

        if phys_count != last_phys_count {
            println!(
                "[display-watch] Physical monitor count changed: {} -> {}",
                last_phys_count, phys_count
            );
            last_phys_count = phys_count;
            if let Err(e) = display::apply_display_config(&cfg, has_clients, true) {
                eprintln!("[display-watch] apply_display_config note: {}", e);
            }
            changed = true;
        } else if phys_count == 0 {
            // Headless safety net: if no physical monitor is connected and IDD should be plugged
            // (e.g. driver just started/restarted), ensure the virtual monitor is created.
            let idd = idd_control::query_status();
            if idd.driver_connected
                && !idd.plugged
                && display::should_plug_virtual(&cfg, phys_count, has_clients)
            {
                println!("[display-watch] Headless state detected with IDD unplugged; plugging virtual monitor...");
                if let Err(e) = display::apply_display_config(&cfg, has_clients, true) {
                    eprintln!("[display-watch] headless plug note: {}", e);
                }
                changed = true;
            }
        }

        if changed || sig != last_sig {
            let refreshed = display::enumerate_monitors();
            last_phys_count = display::physical_monitor_count(&refreshed);
            last_sig = display::monitor_topology_signature(&refreshed);
            last_gen = state.display_generation.fetch_add(1, Ordering::SeqCst) + 1;
        }
    }
}

fn run_discovery_responder(state: Arc<SharedState>, port: u16) {
    let Ok(sock) = UdpSocket::bind(format!("0.0.0.0:{}", port)) else {
        eprintln!("[discovery] Could not bind UDP port {}", port);
        return;
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
    let mut buf = [0u8; 256];

    while !state.shutdown.load(Ordering::Relaxed) {
        if let Ok((n, src)) = sock.recv_from(&mut buf) {
            if n >= DISCOVERY_MAGIC.len() && &buf[..DISCOVERY_MAGIC.len()] == DISCOVERY_MAGIC {
                let cfg = state.config.read().unwrap().clone();
                let monitors = display::enumerate_monitors();
                let idd = idd_control::query_status();
                let reply = DiscoveryReply {
                    host_name: cfg.host_name,
                    port: cfg.listen_port,
                    pin_required: !cfg.pin.is_empty(),
                    idd_connected: idd.driver_connected,
                    monitors: monitors.len(),
                };
                if let Ok(json) = serde_json::to_vec(&reply) {
                    let _ = sock.send_to(&json, src);
                }
            }
        }
    }
}

fn handle_client(stream: TcpStream, peer: String, state: Arc<SharedState>) {
    // CRITICAL on Windows (Winsock2): accepted sockets inherit non-blocking mode from
    // `listener.set_nonblocking(true)`. Switch back to blocking mode immediately so
    // TCP writes don't fail with WSAEWOULDBLOCK when the LAN send buffer fills up.
    if let Err(e) = stream.set_nonblocking(false) {
        eprintln!("[client {}] Failed to set blocking mode: {}", peer, e);
        return;
    }
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let mut reader = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let writer = Arc::new(Mutex::new(stream));

    // 1. Expect HELLO handshake
    let (msg_type, payload) = match protocol::read_frame(&mut reader) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("[client {}] Handshake read failed: {}", peer, e);
            return;
        }
    };
    if msg_type != MSG_HELLO {
        eprintln!("[client {}] Expected HELLO, got 0x{:02x}", peer, msg_type);
        return;
    }

    let hello: HelloMsg = serde_json::from_slice(&payload).unwrap_or(HelloMsg {
        pin: String::new(),
        client_name: "Unknown".into(),
        supported_codecs: Vec::new(),
        flow_control: false,
    });
    let flow_control_enabled = hello.flow_control;
    let client_codecs: Vec<String> = hello
        .supported_codecs
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();

    let cfg_now = state.config.read().unwrap().clone();
    if !cfg_now.pin.is_empty() && cfg_now.pin != hello.pin {
        let reply = WelcomeMsg {
            ok: false,
            error: Some("Invalid PIN".into()),
            config: ServerConfig::default(),
            status: state.snapshot_status(),
        };
        if let Ok(bytes) = serde_json::to_vec(&reply) {
            let mut w = writer.lock().unwrap();
            let _ = protocol::write_frame(&mut *w, MSG_WELCOME, &bytes);
        }
        println!("[client {}] Rejected (bad PIN)", peer);
        return;
    }

    // Apply display policy now that a client is authenticated & connected
    {
        let _op_guard = state.display_op_lock.lock().unwrap();
        let _ = display::apply_display_config(&cfg_now, true, true);
        state.display_generation.fetch_add(1, Ordering::SeqCst);
    }

    let welcome = WelcomeMsg {
        ok: true,
        error: None,
        config: cfg_now,
        status: state.snapshot_status(),
    };
    if let Ok(bytes) = serde_json::to_vec(&welcome) {
        let mut w = writer.lock().unwrap();
        if protocol::write_frame(&mut *w, MSG_WELCOME, &bytes).is_err() {
            return;
        }
    }

    println!("[client {}] Authenticated ({})", peer, hello.client_name);
    state.active_clients.fetch_add(1, Ordering::SeqCst);

    // Clear read timeout for ongoing session (keepalive via PING or normal traffic)
    let _ = reader.set_read_timeout(Some(Duration::from_secs(30)));

    // Shared active monitor cache updated by video thread and used by input injection
    let current_monitor: Arc<RwLock<Option<MonitorInfo>>> =
        Arc::new(RwLock::new(state.snapshot_status().active_monitor));
    let client_alive = Arc::new(AtomicBool::new(true));
    let force_keyframe_req = Arc::new(AtomicBool::new(true));
    // Sliding-window flow control: keeps at most 2 video frames in flight so TCP buffers
    // never accumulate multi-frame latency backlog during decoder init or network hiccups.
    let inflight = Arc::new((Mutex::new(0usize), Condvar::new()));

    // 2. Spawn video capture & streaming thread
    let vid_writer = Arc::clone(&writer);
    let vid_state = Arc::clone(&state);
    let vid_monitor = Arc::clone(&current_monitor);
    let vid_alive = Arc::clone(&client_alive);
    let vid_force_kf = Arc::clone(&force_keyframe_req);
    let vid_inflight = Arc::clone(&inflight);
    let vid_peer = peer.clone();
    let vid_codecs = client_codecs;
    let video_thread = std::thread::spawn(move || {
        let mut capturer = ScreenCapturer::new();
        let mut idd_cap: Option<IddSharedCapturer> = None;
        let mut idd_retry_after = Instant::now();
        let mut idd_bgra_buf: Vec<u8> = Vec::new();
        let mut dxgi: Option<DxgiCapturer> = None;
        let mut dxgi_retry_after = Instant::now();
        let mut dxgi_bgra_buf: Vec<u8> = Vec::new();
        let mut encoder: Option<MfVideoEncoder> = None;
        let mut active_req_key: Option<(VideoCodec, EncoderPreference, u32, u32, u32, u32, u32)> = None;
        let mut failed_codec_key: Option<(VideoCodec, EncoderPreference, u32, u32, u32, u32, u32)> = None;
        let mut last_encoder_desc = String::new();
        let mut last_enum = Instant::now() - Duration::from_secs(5);
        let mut last_desk_check = Instant::now() - Duration::from_secs(5);
        let mut last_sent_at = Instant::now() - Duration::from_secs(5);
        let mut last_gen = vid_state.display_generation.load(Ordering::SeqCst);
        let mut force_keyframe = true;

        while vid_alive.load(Ordering::Relaxed) && !vid_state.shutdown.load(Ordering::Relaxed) {
            // Backpressure: keep at most 1 frame in flight so neither TCP buffers nor the
            // encoder/decoder pipeline can accumulate multi-frame visual lag.
            if flow_control_enabled {
                let (ref lock, ref cvar) = *vid_inflight;
                let mut count = lock.lock().unwrap();
                let wait_deadline = Instant::now() + Duration::from_millis(200);
                while *count >= 1
                    && vid_alive.load(Ordering::Relaxed)
                    && !vid_state.shutdown.load(Ordering::Relaxed)
                {
                    let Some(rem) = wait_deadline.checked_duration_since(Instant::now()) else {
                        *count = 0;
                        break;
                    };
                    let (guard, timeout_res) = cvar.wait_timeout(count, rem).unwrap();
                    count = guard;
                    if timeout_res.timed_out() {
                        *count = 0;
                        break;
                    }
                }
            }
            if !vid_alive.load(Ordering::Relaxed) || vid_state.shutdown.load(Ordering::Relaxed) {
                break;
            }

            let frame_start = Instant::now();
            let cfg = vid_state.config.read().unwrap().clone();
            let target_interval = Duration::from_micros(1_000_000 / (cfg.stream.fps.max(1) as u64));

            // Check desktop switch at most once per second (avoids per-frame kernel overhead)
            let switched = if last_desk_check.elapsed() >= Duration::from_secs(1) {
                last_desk_check = Instant::now();
                crate::capture::attach_to_input_desktop()
            } else {
                false
            };
            let cur_gen = vid_state.display_generation.load(Ordering::SeqCst);
            let gen_changed = cur_gen != last_gen;
            if gen_changed || switched || last_enum.elapsed() >= Duration::from_secs(2) {
                let monitors = display::enumerate_monitors();
                let chosen = display::resolve_target_monitor(&monitors, &cfg);
                *vid_monitor.write().unwrap() = chosen;
                last_enum = Instant::now();
                if switched {
                    dxgi = None;
                }
                if gen_changed {
                    last_gen = cur_gen;
                    dxgi = None;
                    force_keyframe = true;
                    send_config_state(
                        &vid_writer,
                        &vid_state,
                        true,
                        Some("Display hardware change detected; monitor list updated.".into()),
                    );
                }
            }

            let target = vid_monitor.read().unwrap().clone();
            if let Some(mon) = target {
                let desired_codec = negotiate_codec(&cfg.stream.codec, &vid_codecs);
                let src_w = mon.width.max(1);
                let src_h = mon.height.max(1);
                let out_w = (((src_w as f32 * cfg.stream.scale).round() as u32).clamp(64, src_w) & !1).max(64);
                let out_h = (((src_h as f32 * cfg.stream.scale).round() as u32).clamp(64, src_h) & !1).max(64);

                let use_mf = desired_codec != VideoCodec::Jpeg;
                if use_mf {
                    let pref = EncoderPreference::from_config_str(&cfg.stream.encoder_preference);
                    let kf_sec = cfg.stream.keyframe_interval_sec.clamp(1, 10);
                    let key = (
                        desired_codec,
                        pref,
                        out_w,
                        out_h,
                        cfg.stream.fps,
                        cfg.stream.bitrate_kbps,
                        kf_sec,
                    );
                    let need_recreate = active_req_key != Some(key) || encoder.is_none();

                    if need_recreate && failed_codec_key != Some(key) {
                        encoder = None;
                        active_req_key = None;
                        dxgi = None;
                        match create_encoder_with_fallback(
                            desired_codec,
                            &vid_codecs,
                            out_w,
                            out_h,
                            cfg.stream.fps,
                            cfg.stream.bitrate_kbps,
                            pref,
                            kf_sec,
                        ) {
                            Ok(enc) => {
                                let desc = enc.description();
                                println!("[video] Active encoder: {} ({}x{} @ {}fps, {} kbps)", desc, out_w, out_h, cfg.stream.fps, cfg.stream.bitrate_kbps);
                                if desc != last_encoder_desc {
                                    *vid_state.active_encoder.write().unwrap() = desc.clone();
                                    last_encoder_desc = desc;
                                }
                                encoder = Some(enc);
                                active_req_key = Some(key);
                                failed_codec_key = None;
                                force_keyframe = true;
                            }
                            Err(e) => {
                                eprintln!("[video] Hardware/MF encoder unavailable ({}); falling back to JPEG", e);
                                failed_codec_key = Some(key);
                            }
                        }
                    }
                } else {
                    encoder = None;
                    active_req_key = None;
                    failed_codec_key = None;
                }

                let is_myidd_mon = display::is_myidd_adapter(&mon.adapter_name);
                if is_myidd_mon {
                    if idd_cap.is_none() && Instant::now() >= idd_retry_after {
                        match IddSharedCapturer::open() {
                            Ok(cap) => {
                                println!(
                                    "[capture] Direct MyIDD SwapChain shared framebuffer active on {}",
                                    mon.device_name
                                );
                                idd_cap = Some(cap);
                            }
                            Err(_) => {
                                idd_retry_after = Instant::now() + Duration::from_secs(2);
                            }
                        }
                    }
                } else {
                    idd_cap = None;
                }

                if let Some(ref mut enc) = encoder {
                    if vid_force_kf.swap(false, Ordering::SeqCst) {
                        force_keyframe = true;
                    }

                    let mut encoded_res: Option<Result<Option<crate::encoder::EncodedFrame>, String>> = None;
                    let mut used_no_change = false;
                    let mut idd_active = false;
                    let mut capture_ts = now_millis();

                    // Priority 1: Direct MyIDD Driver SwapChain Framebuffer (zero DXGI API
                    // competition, captures WDA_EXCLUDEFROMCAPTURE / overlays / all DWM layers).
                    if is_myidd_mon {
                        if let Some(ref mut icap) = idd_cap {
                            let wait_ms = (target_interval.as_millis() as u32).clamp(2, 16);
                            match icap.acquire_frame(wait_ms, &mut idd_bgra_buf) {
                                IddCaptureStatus::FrameReady { width, height } => {
                                    idd_active = true;
                                    dxgi = None; // Release any DXGI duplication slot
                                    capture_ts = now_millis();
                                    encoded_res = Some(enc.encode_bgra(
                                        &idd_bgra_buf,
                                        width,
                                        height,
                                        force_keyframe,
                                    ));
                                }
                                IddCaptureStatus::NoChange => {
                                    idd_active = true;
                                    dxgi = None;
                                    let need_refresh = force_keyframe
                                        || last_sent_at.elapsed() >= Duration::from_millis(500);
                                    if need_refresh && icap.has_frame() && !idd_bgra_buf.is_empty() {
                                        capture_ts = now_millis();
                                        encoded_res = Some(enc.encode_bgra(
                                            &idd_bgra_buf,
                                            icap.width(),
                                            icap.height(),
                                            force_keyframe,
                                        ));
                                    } else if icap.has_frame() {
                                        used_no_change = true;
                                    } else {
                                        idd_active = false;
                                    }
                                }
                                IddCaptureStatus::Unavailable => {
                                    // Driver may not have presented its first frame yet; fall through.
                                    idd_active = false;
                                }
                            }
                        }
                    }

                    // Priority 2: DXGI 1.5 DuplicateOutput1 / DXGI 1.2 DuplicateOutput
                    if !idd_active {
                        let dxgi_ok = dxgi.as_ref().map(|d| d.matches_monitor(&mon)).unwrap_or(false);
                        if !dxgi_ok && Instant::now() >= dxgi_retry_after {
                            dxgi = None;
                            match DxgiCapturer::new(&mon, enc.d3d_device()) {
                                Ok(d) => {
                                    let zero_copy = enc
                                        .d3d_device()
                                        .map(|dev| d.shares_device_with(dev))
                                        .unwrap_or(false);
                                    println!(
                                        "[capture] DXGI Desktop Duplication active on {} ({}x{}, zero_copy_gpu={})",
                                        mon.device_name,
                                        d.width(),
                                        d.height(),
                                        zero_copy
                                    );
                                    dxgi = Some(d);
                                }
                                Err(_) => {
                                    dxgi_retry_after = Instant::now() + Duration::from_secs(2);
                                }
                            }
                        }

                        if let Some(ref mut d) = dxgi {
                            let wait_ms = (target_interval.as_millis() as u32).clamp(2, 16);
                            match d.acquire_frame(wait_ms, &mon, cfg.stream.capture_cursor) {
                                DxgiCaptureStatus::FrameReady => {
                                    capture_ts = now_millis();
                                    let same_gpu = enc
                                        .d3d_device()
                                        .map(|dev| d.shares_device_with(dev))
                                        .unwrap_or(false);
                                    if same_gpu {
                                        encoded_res = Some(enc.encode_d3d11_texture(
                                            d.gpu_texture(),
                                            d.width(),
                                            d.height(),
                                            force_keyframe,
                                        ));
                                    } else if let Ok((w, h)) = d.read_bgra(&mut dxgi_bgra_buf) {
                                        encoded_res = Some(enc.encode_bgra(
                                            &dxgi_bgra_buf,
                                            w,
                                            h,
                                            force_keyframe,
                                        ));
                                    }
                                }
                                DxgiCaptureStatus::NoChange => {
                                    let need_refresh = force_keyframe
                                        || last_sent_at.elapsed() >= Duration::from_millis(500);
                                    if need_refresh && d.has_frame() {
                                        capture_ts = now_millis();
                                        let same_gpu = enc
                                            .d3d_device()
                                            .map(|dev| d.shares_device_with(dev))
                                            .unwrap_or(false);
                                        if same_gpu {
                                            encoded_res = Some(enc.encode_d3d11_texture(
                                                d.gpu_texture(),
                                                d.width(),
                                                d.height(),
                                                force_keyframe,
                                            ));
                                        } else if let Ok((w, h)) = d.read_bgra(&mut dxgi_bgra_buf) {
                                            encoded_res = Some(enc.encode_bgra(
                                                &dxgi_bgra_buf,
                                                w,
                                                h,
                                                force_keyframe,
                                            ));
                                        }
                                    } else if !d.has_frame() {
                                        // Very first frame on a static desktop: grab immediately via GDI
                                    } else {
                                        used_no_change = true;
                                    }
                                }
                                DxgiCaptureStatus::Lost(reason) => {
                                    eprintln!("[capture] DXGI lost ({}); falling back temporarily", reason);
                                    dxgi = None;
                                    dxgi_retry_after = Instant::now() + Duration::from_millis(500);
                                }
                            }
                        }
                    }

                    // Skip extra sleep when direct IDD or DXGI already waited for changes
                    if used_no_change {
                        continue;
                    }

                    // Fallback to GDI capture if DXGI wasn't ready or failed
                    if encoded_res.is_none() {
                        capture_ts = now_millis();
                        match capturer.capture_bgra(&mon, cfg.stream.capture_cursor) {
                            Ok((cap_w, cap_h, bgra)) => {
                                encoded_res = Some(enc.encode_bgra(bgra, cap_w, cap_h, force_keyframe));
                            }
                            Err(e) => {
                                eprintln!("[capture] {}", e);
                                std::thread::sleep(Duration::from_millis(100));
                            }
                        }
                    }

                    if let Some(res) = encoded_res {
                        match res {
                            Ok(Some(frame)) => {
                                force_keyframe = false;
                                last_sent_at = Instant::now();
                                let flags = if frame.is_keyframe { 1u8 } else { 0u8 };
                                let mut frame_payload = Vec::with_capacity(14 + frame.data.len());
                                frame_payload.push(frame.codec.wire_id());
                                frame_payload.push(flags);
                                frame_payload.extend_from_slice(&frame.width.to_be_bytes());
                                frame_payload.extend_from_slice(&frame.height.to_be_bytes());
                                frame_payload.extend_from_slice(&capture_ts.to_be_bytes());
                                frame_payload.extend_from_slice(&frame.data);

                                let write_res = {
                                    let mut guard = vid_writer.lock().unwrap();
                                    protocol::write_frame(&mut *guard, MSG_VIDEO_FRAME_V2, &frame_payload)
                                };
                                if let Err(e) = write_res {
                                    eprintln!("[client {}] Video send closed: {}", vid_peer, e);
                                    vid_alive.store(false, Ordering::Relaxed);
                                    break;
                                }
                                if flow_control_enabled {
                                    let (ref lock, _) = *vid_inflight;
                                    *lock.lock().unwrap() += 1;
                                }
                            }
                            Ok(None) => {}
                            Err(e) => {
                                eprintln!("[video] Encode error ({}); resetting encoder", e);
                                encoder = None;
                                dxgi = None;
                                force_keyframe = true;
                            }
                        }
                    }
                } else {
                    // JPEG mode (explicit or fallback): prefer MyIDD direct swapchain when active
                    if last_encoder_desc != "JPEG (CPU)" {
                        *vid_state.active_encoder.write().unwrap() = "JPEG (CPU)".into();
                        last_encoder_desc = "JPEG (CPU)".into();
                    }
                    let jpeg_res = if is_myidd_mon {
                        if let Some(ref mut icap) = idd_cap {
                            if let Some((w, h)) = icap.read_latest_frame(&mut idd_bgra_buf) {
                                capturer.encode_bgra_to_jpeg(
                                    &idd_bgra_buf,
                                    w,
                                    h,
                                    cfg.stream.scale,
                                    cfg.stream.quality,
                                )
                            } else {
                                capturer.capture_jpeg(
                                    &mon,
                                    cfg.stream.scale,
                                    cfg.stream.quality,
                                    cfg.stream.capture_cursor,
                                )
                            }
                        } else {
                            capturer.capture_jpeg(
                                &mon,
                                cfg.stream.scale,
                                cfg.stream.quality,
                                cfg.stream.capture_cursor,
                            )
                        }
                    } else {
                        capturer.capture_jpeg(
                            &mon,
                            cfg.stream.scale,
                            cfg.stream.quality,
                            cfg.stream.capture_cursor,
                        )
                    };
                    match jpeg_res {
                        Ok((w, h, jpeg)) => {
                            last_sent_at = Instant::now();
                            let ts = now_millis();
                            let mut frame_payload = Vec::with_capacity(12 + jpeg.len());
                            frame_payload.extend_from_slice(&w.to_be_bytes());
                            frame_payload.extend_from_slice(&h.to_be_bytes());
                            frame_payload.extend_from_slice(&ts.to_be_bytes());
                            frame_payload.extend_from_slice(&jpeg);

                            let write_res = {
                                let mut guard = vid_writer.lock().unwrap();
                                protocol::write_frame(&mut *guard, MSG_VIDEO_FRAME, &frame_payload)
                            };
                            if let Err(e) = write_res {
                                eprintln!("[client {}] Video send closed: {}", vid_peer, e);
                                vid_alive.store(false, Ordering::Relaxed);
                                break;
                            }
                        }
                        Err(e) => {
                            eprintln!("[capture] {}", e);
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
            } else {
                std::thread::sleep(Duration::from_millis(200));
            }

            let elapsed = frame_start.elapsed();
            if elapsed < target_interval {
                std::thread::sleep(target_interval - elapsed);
            }
        }
    });

    // 3. Control & input receive loop
    while client_alive.load(Ordering::Relaxed) && !state.shutdown.load(Ordering::Relaxed) {
        let (msg_type, payload) = match protocol::read_frame(&mut reader) {
            Ok(f) => f,
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(e) => {
                eprintln!("[client {}] Control read closed: {}", peer, e);
                break;
            }
        };

        match msg_type {
            MSG_MOUSE_EVENT => {
                if payload.len() >= 14 {
                    let allow = state.config.read().unwrap().input.allow_mouse;
                    if allow {
                        if let Some(mon) = current_monitor.read().unwrap().clone() {
                            let action = payload[0];
                            let button = payload[1];
                            let x_norm = f32::from_be_bytes([
                                payload[2], payload[3], payload[4], payload[5],
                            ]);
                            let y_norm = f32::from_be_bytes([
                                payload[6], payload[7], payload[8], payload[9],
                            ]);
                            let delta = i32::from_be_bytes([
                                payload[10],
                                payload[11],
                                payload[12],
                                payload[13],
                            ]);
                            input::inject_mouse(action, button, x_norm, y_norm, delta, &mon);
                        }
                    }
                }
            }
            MSG_KEY_EVENT => {
                if payload.len() >= 6 {
                    let allow = state.config.read().unwrap().input.allow_keyboard;
                    if allow {
                        let is_down = payload[0] != 0;
                        let vk = u16::from_be_bytes([payload[1], payload[2]]);
                        let scan = u16::from_be_bytes([payload[3], payload[4]]);
                        let flags = payload[5];
                        input::inject_key(is_down, vk, scan, flags);
                    }
                }
            }
            MSG_GET_CONFIG => {
                send_config_state(&writer, &state, true, None);
            }
            MSG_UPDATE_CONFIG => {
                match serde_json::from_slice::<ServerConfig>(&payload) {
                    Ok(mut new_cfg) => {
                        let _op_guard = state.display_op_lock.lock().unwrap();
                        new_cfg.sanitize();
                        let save_res = new_cfg.save(&state.config_path);
                        {
                            *state.config.write().unwrap() = new_cfg.clone();
                        }
                        let apply_res = display::apply_display_config(&new_cfg, true, true);
                        state.display_generation.fetch_add(1, Ordering::SeqCst);
                        // Refresh active monitor immediately
                        let monitors = display::enumerate_monitors();
                        *current_monitor.write().unwrap() =
                            display::resolve_target_monitor(&monitors, &new_cfg);

                        let err_msg = match (save_res, apply_res) {
                            (Err(e), _) => Some(format!("Saved failed: {}", e)),
                            (_, Err(e)) => Some(format!("Config saved, display apply note: {}", e)),
                            _ => None,
                        };
                        send_config_state(&writer, &state, err_msg.is_none(), err_msg);
                    }
                    Err(e) => {
                        send_config_state(
                            &writer,
                            &state,
                            false,
                            Some(format!("Invalid config JSON: {}", e)),
                        );
                    }
                }
            }
            MSG_DRIVER_ACTION => {
                let mut ok_flag = true;
                let note_msg: Option<String>;
                match serde_json::from_slice::<DriverActionMsg>(&payload) {
                    Ok(req) => {
                        let mut cfg = state.config.read().unwrap().clone();
                        if let Some(res_str) = req.resolution.as_deref() {
                            if !res_str.is_empty() {
                                cfg.display.resolution = res_str.to_string();
                            }
                        }
                        if let Some(hz) = req.refresh_rate {
                            cfg.display.refresh_rate = hz;
                        }
                        cfg.sanitize();
                        let (w, h) = cfg.parse_resolution().unwrap_or((1920, 1080));
                        let hz = cfg.display.refresh_rate;

                        match req.action.as_str() {
                            "plug_virtual" => {
                                let _op_guard = state.display_op_lock.lock().unwrap();
                                // If virtual_display_mode was "disabled", switch to "always_on" so watcher won't immediately unplug it
                                if cfg.display.virtual_display_mode == "disabled" {
                                    cfg.display.virtual_display_mode = "always_on".into();
                                    let _ = cfg.save(&state.config_path);
                                    *state.config.write().unwrap() = cfg.clone();
                                }
                                let st = idd_control::plug_virtual_monitor(w, h, hz);
                                if !st.driver_connected || st.message.is_some() {
                                    ok_flag = false;
                                    note_msg =
                                        st.message.or_else(|| Some("IDD plug failed".into()));
                                } else {
                                    let _ = display::wait_for_virtual_monitor(1800);
                                    if let Err(e) = display::apply_display_config(&cfg, true, false)
                                    {
                                        note_msg = Some(format!(
                                            "Virtual display plugged ({}x{}@{}Hz), topology note: {}",
                                            w, h, hz, e
                                        ));
                                    } else {
                                        note_msg = Some(format!(
                                            "Virtual display plugged ({}x{}@{}Hz).",
                                            w, h, hz
                                        ));
                                    }
                                    state.display_generation.fetch_add(1, Ordering::SeqCst);
                                }
                            }
                            "unplug_virtual" => {
                                let _op_guard = state.display_op_lock.lock().unwrap();
                                // Disable Full IDD Control / exclusive mode FIRST so display watcher
                                // never re-plugs the virtual monitor or re-detaches physical displays.
                                let mut updated = state.config.read().unwrap().clone();
                                updated.display.full_idd_control = false;
                                if updated.display.monitor_role == "only" {
                                    updated.display.monitor_role = "secondary".into();
                                }
                                if updated.display.target_monitor.eq_ignore_ascii_case("virtual") {
                                    updated.display.target_monitor = "auto".into();
                                }
                                updated.display.virtual_display_mode = "disabled".into();
                                updated.sanitize();
                                let _ = updated.save(&state.config_path);
                                *state.config.write().unwrap() = updated.clone();
                                cfg = updated;

                                match display::unplug_virtual_and_recover_physical() {
                                    Ok(phys_active) => {
                                        // If physical monitor(s) are active, restore smart default mode
                                        // ("auto_when_headless") which keeps IDD unplugged while physical exists.
                                        if phys_active > 0 {
                                            cfg.display.virtual_display_mode =
                                                "auto_when_headless".into();
                                            let _ = cfg.save(&state.config_path);
                                            *state.config.write().unwrap() = cfg.clone();
                                        }
                                        state.display_generation.fetch_add(1, Ordering::SeqCst);
                                        note_msg = Some(format!(
                                            "Virtual display unplugged (active physical monitors: {}).",
                                            phys_active
                                        ));
                                    }
                                    Err(e) => {
                                        ok_flag = false;
                                        note_msg = Some(e);
                                    }
                                }
                            }
                            "set_virtual_mode" => {
                                let _op_guard = state.display_op_lock.lock().unwrap();
                                let st = idd_control::set_virtual_mode(w, h, hz);
                                if !st.driver_connected || st.message.is_some() {
                                    ok_flag = false;
                                    note_msg =
                                        st.message.or_else(|| Some("IDD set_mode failed".into()));
                                } else {
                                    let _ = display::wait_for_virtual_monitor(1800);
                                    state.display_generation.fetch_add(1, Ordering::SeqCst);
                                    note_msg = Some(format!(
                                        "Virtual display mode updated to {}x{}@{}Hz.",
                                        w, h, hz
                                    ));
                                }
                            }
                            "recover_physical" => {
                                let _op_guard = state.display_op_lock.lock().unwrap();
                                // Disable Full IDD Control / virtual-only mode BEFORE recovering physical
                                // monitors so the display watcher doesn't immediately detach them again!
                                let mut updated = state.config.read().unwrap().clone();
                                let was_exclusive = updated.display.full_idd_control
                                    || updated.display.monitor_role == "only";
                                updated.display.full_idd_control = false;
                                if updated.display.monitor_role == "only" {
                                    updated.display.monitor_role = "secondary".into();
                                }
                                if updated.display.target_monitor.eq_ignore_ascii_case("virtual") {
                                    updated.display.target_monitor = "auto".into();
                                }
                                updated.sanitize();
                                let _ = updated.save(&state.config_path);
                                *state.config.write().unwrap() = updated.clone();
                                cfg = updated;

                                let recovered = display::recover_detached_physical_monitors(true);
                                let phys_active =
                                    display::physical_monitor_count(&display::enumerate_monitors());
                                state.display_generation.fetch_add(1, Ordering::SeqCst);
                                note_msg = Some(if was_exclusive {
                                    format!(
                                        "Disabled Full IDD / Virtual-Only mode and recovered physical monitors (re-attached {}, active physical: {}).",
                                        recovered, phys_active
                                    )
                                } else {
                                    format!(
                                        "Physical monitor recovery ran (re-attached {}, active physical: {}).",
                                        recovered, phys_active
                                    )
                                });
                            }
                            "force_keyframe" => {
                                force_keyframe_req.store(true, Ordering::SeqCst);
                                note_msg = Some("Requested immediate video keyframe (IDR).".into());
                            }
                            "apply_topology" => {
                                let _op_guard = state.display_op_lock.lock().unwrap();
                                if let Err(e) = display::apply_display_config(&cfg, true, false) {
                                    ok_flag = false;
                                    note_msg = Some(e);
                                } else {
                                    state.display_generation.fetch_add(1, Ordering::SeqCst);
                                    note_msg = Some("Display topology applied.".into());
                                }
                            }
                            "refresh_displays" => {
                                note_msg = Some("Display list refreshed.".into());
                            }
                            "send_cad" => {
                                if let Err(e) = input::send_ctrl_alt_del() {
                                    ok_flag = false;
                                    note_msg = Some(format!("Ctrl+Alt+Del failed: {}", e));
                                } else {
                                    note_msg = Some("Sent Ctrl+Alt+Del (SAS) to host.".into());
                                }
                            }
                            "enable_full_idd" | "disable_full_idd" => {
                                let _op_guard = state.display_op_lock.lock().unwrap();
                                let enable = req.action == "enable_full_idd";
                                let mut updated = state.config.read().unwrap().clone();
                                updated.display.full_idd_control = enable;
                                if !enable && updated.display.monitor_role == "only" {
                                    updated.display.monitor_role = "secondary".into();
                                }
                                if !enable
                                    && updated
                                        .display
                                        .target_monitor
                                        .eq_ignore_ascii_case("virtual")
                                {
                                    updated.display.target_monitor = "auto".into();
                                }
                                updated.sanitize();
                                let _ = updated.save(&state.config_path);
                                *state.config.write().unwrap() = updated.clone();
                                cfg = updated;
                                if let Err(e) = display::apply_display_config(&cfg, true, true) {
                                    ok_flag = false;
                                    note_msg = Some(format!("Full IDD toggle note: {}", e));
                                } else {
                                    note_msg = Some(if enable {
                                        "Full Control via IDD Driver enabled.".into()
                                    } else {
                                        "Full Control via IDD Driver disabled.".into()
                                    });
                                }
                                state.display_generation.fetch_add(1, Ordering::SeqCst);
                            }
                            other => {
                                ok_flag = false;
                                note_msg = Some(format!("Unknown action: {}", other));
                            }
                        }
                        let monitors = display::enumerate_monitors();
                        *current_monitor.write().unwrap() =
                            display::resolve_target_monitor(&monitors, &cfg);
                    }
                    Err(e) => {
                        ok_flag = false;
                        note_msg = Some(format!("Invalid driver action JSON: {}", e));
                    }
                }
                send_config_state(&writer, &state, ok_flag, note_msg);
            }
            MSG_FRAME_ACK => {
                let (ref lock, ref cvar) = *inflight;
                let mut count = lock.lock().unwrap();
                *count = count.saturating_sub(1);
                cvar.notify_one();
            }
            MSG_PING => {
                let mut w = writer.lock().unwrap();
                let _ = protocol::write_frame(&mut *w, MSG_PONG, &payload);
            }
            _ => {}
        }
    }

    client_alive.store(false, Ordering::Relaxed);
    {
        let (ref lock, ref cvar) = *inflight;
        *lock.lock().unwrap() = 0;
        cvar.notify_all();
    }
    let _ = video_thread.join();
    let remaining = state
        .active_clients
        .fetch_sub(1, Ordering::SeqCst)
        .saturating_sub(1);

    // When the last client disconnects, restore any detached physical monitors (for
    // full_idd_control / monitor_role == "only") and unplug IDD if virtual_display_mode == "on_connect".
    let cfg_end = state.config.read().unwrap().clone();
    if remaining == 0
        && (cfg_end.display.full_idd_control
            || cfg_end.display.monitor_role == "only"
            || cfg_end.display.virtual_display_mode == "on_connect")
    {
        let _op_guard = state.display_op_lock.lock().unwrap();
        let _ = display::apply_display_config(&cfg_end, false, true);
        state.display_generation.fetch_add(1, Ordering::SeqCst);
    }

    println!("[client {}] Disconnected.", peer);
}

fn send_config_state(
    writer: &Arc<Mutex<TcpStream>>,
    state: &Arc<SharedState>,
    ok: bool,
    error: Option<String>,
) {
    let msg = ConfigStateMsg {
        ok,
        error,
        config: state.config.read().unwrap().clone(),
        status: state.snapshot_status(),
    };
    if let Ok(bytes) = serde_json::to_vec(&msg) {
        let mut w = writer.lock().unwrap();
        let _ = protocol::write_frame(&mut *w, MSG_CONFIG_STATE, &bytes);
    }
}

fn negotiate_codec(configured: &str, client_codecs: &[String]) -> VideoCodec {
    let preferred = VideoCodec::from_config_str(configured);
    if preferred == VideoCodec::Jpeg || client_codecs.is_empty() {
        return VideoCodec::Jpeg;
    }
    let supports = |c: VideoCodec| client_codecs.iter().any(|s| s == c.as_str());
    if supports(preferred) {
        return preferred;
    }
    if preferred == VideoCodec::H265 && supports(VideoCodec::H264) {
        return VideoCodec::H264;
    }
    VideoCodec::Jpeg
}

#[allow(clippy::too_many_arguments)]
fn create_encoder_with_fallback(
    preferred: VideoCodec,
    client_codecs: &[String],
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
    pref: EncoderPreference,
    keyframe_interval_sec: u32,
) -> Result<MfVideoEncoder, String> {
    match MfVideoEncoder::new(preferred, width, height, fps, bitrate_kbps, pref, keyframe_interval_sec) {
        Ok(enc) => Ok(enc),
        Err(first_err) => {
            if preferred == VideoCodec::H265 && client_codecs.iter().any(|s| s == "h264") {
                eprintln!(
                    "[video] H.265 init failed ({}); trying H.264 fallback...",
                    first_err
                );
                MfVideoEncoder::new(
                    VideoCodec::H264,
                    width,
                    height,
                    fps,
                    bitrate_kbps,
                    pref,
                    keyframe_interval_sec,
                )
            } else {
                Err(first_err)
            }
        }
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
