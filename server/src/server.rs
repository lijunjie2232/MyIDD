use crate::capture::ScreenCapturer;
use crate::config::ServerConfig;
use crate::display::{self, MonitorInfo};
use crate::idd_control::{self, IddDriverStatus};
use crate::input;
use crate::protocol::{
    self, DISCOVERY_MAGIC, MSG_CONFIG_STATE, MSG_DRIVER_ACTION, MSG_GET_CONFIG, MSG_HELLO,
    MSG_KEY_EVENT, MSG_MOUSE_EVENT, MSG_PING, MSG_PONG, MSG_UPDATE_CONFIG, MSG_VIDEO_FRAME,
    MSG_WELCOME,
};
use serde::{Deserialize, Serialize};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize)]
pub struct HostStatus {
    pub monitors: Vec<MonitorInfo>,
    pub active_monitor: Option<MonitorInfo>,
    pub idd: IddDriverStatus,
    pub running_as_service: bool,
}

#[derive(Deserialize)]
struct HelloMsg {
    #[serde(default)]
    pin: String,
    #[serde(default)]
    client_name: String,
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
}

impl SharedState {
    pub fn snapshot_status(&self) -> HostStatus {
        let cfg = self.config.read().unwrap().clone();
        let monitors = display::enumerate_monitors();
        let active_monitor = display::resolve_target_monitor(&monitors, &cfg);
        let idd = idd_control::query_status();
        HostStatus {
            monitors,
            active_monitor,
            idd,
            running_as_service: self.running_as_service,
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
    });

    // Start UDP LAN discovery beacon responder
    let disc_state = Arc::clone(&state);
    std::thread::spawn(move || run_discovery_responder(disc_state, discovery_port));

    // Start dynamic physical-monitor hotplug watcher
    let watch_state = Arc::clone(&state);
    std::thread::spawn(move || run_display_watcher(watch_state));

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

    state.shutdown.store(true, Ordering::Relaxed);
    println!("[server] Shutting down.");
    Ok(())
}

fn run_display_watcher(state: Arc<SharedState>) {
    crate::capture::attach_to_input_desktop();
    let initial_monitors = display::enumerate_monitors();
    let mut last_phys_count = display::physical_monitor_count(&initial_monitors);
    let mut last_sig = display::monitor_topology_signature(&initial_monitors);

    while !state.shutdown.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(500));
        if state.shutdown.load(Ordering::Relaxed) {
            break;
        }

        crate::capture::attach_to_input_desktop();
        let monitors = display::enumerate_monitors();
        let phys_count = display::physical_monitor_count(&monitors);
        let sig = display::monitor_topology_signature(&monitors);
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
            state.display_generation.fetch_add(1, Ordering::SeqCst);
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
    });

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

    // Apply on_connect virtual display policy if configured
    let _ = display::apply_display_config(&cfg_now, true, true);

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

    // 2. Spawn video capture & streaming thread
    let vid_writer = Arc::clone(&writer);
    let vid_state = Arc::clone(&state);
    let vid_monitor = Arc::clone(&current_monitor);
    let vid_alive = Arc::clone(&client_alive);
    let vid_peer = peer.clone();
    let video_thread = std::thread::spawn(move || {
        let mut capturer = ScreenCapturer::new();
        let mut last_enum = Instant::now() - Duration::from_secs(5);
        let mut last_gen = vid_state.display_generation.load(Ordering::SeqCst);

        while vid_alive.load(Ordering::Relaxed) && !vid_state.shutdown.load(Ordering::Relaxed) {
            let frame_start = Instant::now();
            let cfg = vid_state.config.read().unwrap().clone();

            // Re-enumerate displays immediately on hotplug/topology change or desktop switch, else every 2s
            let switched = crate::capture::attach_to_input_desktop();
            let cur_gen = vid_state.display_generation.load(Ordering::SeqCst);
            let gen_changed = cur_gen != last_gen;
            if gen_changed || switched || last_enum.elapsed() >= Duration::from_secs(2) {
                let monitors = display::enumerate_monitors();
                let chosen = display::resolve_target_monitor(&monitors, &cfg);
                *vid_monitor.write().unwrap() = chosen;
                last_enum = Instant::now();
                if gen_changed {
                    last_gen = cur_gen;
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
                match capturer.capture_jpeg(
                    &mon,
                    cfg.stream.scale,
                    cfg.stream.quality,
                    cfg.stream.capture_cursor,
                ) {
                    Ok((w, h, jpeg)) => {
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
                        std::thread::sleep(Duration::from_millis(250));
                    }
                }
            } else {
                std::thread::sleep(Duration::from_millis(300));
            }

            let target_interval = Duration::from_micros(1_000_000 / (cfg.stream.fps.max(1) as u64));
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
                        new_cfg.sanitize();
                        let save_res = new_cfg.save(&state.config_path);
                        let apply_res = display::apply_display_config(&new_cfg, true, true);
                        {
                            *state.config.write().unwrap() = new_cfg.clone();
                        }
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
                                }
                            }
                            "unplug_virtual" => {
                                let st = idd_control::unplug_virtual_monitor();
                                if !st.driver_connected || st.message.is_some() {
                                    ok_flag = false;
                                    note_msg =
                                        st.message.or_else(|| Some("IDD unplug failed".into()));
                                } else {
                                    std::thread::sleep(Duration::from_millis(450));
                                    note_msg = Some("Virtual display unplugged.".into());
                                }
                            }
                            "apply_topology" => {
                                if let Err(e) = display::apply_display_config(&cfg, true, false) {
                                    ok_flag = false;
                                    note_msg = Some(e);
                                } else {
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
                                let enable = req.action == "enable_full_idd";
                                let mut updated = state.config.read().unwrap().clone();
                                updated.display.full_idd_control = enable;
                                if !enable && updated.display.monitor_role == "only" {
                                    updated.display.monitor_role = "secondary".into();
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
            MSG_PING => {
                let mut w = writer.lock().unwrap();
                let _ = protocol::write_frame(&mut *w, MSG_PONG, &payload);
            }
            _ => {}
        }
    }

    client_alive.store(false, Ordering::Relaxed);
    let _ = video_thread.join();
    let remaining = state
        .active_clients
        .fetch_sub(1, Ordering::SeqCst)
        .saturating_sub(1);

    // If virtual_display_mode == "on_connect", unplug when last client disconnects
    let cfg_end = state.config.read().unwrap().clone();
    if cfg_end.display.virtual_display_mode == "on_connect" && remaining == 0 {
        let _ = display::apply_display_config(&cfg_end, false, true);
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

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
