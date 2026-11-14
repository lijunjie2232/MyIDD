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

