mod capture;
mod config;
mod display;
mod dxgi_capture;
mod encoder;
mod idd_capture;
mod idd_control;
mod input;
mod protocol;
mod server;
mod service;

use config::ServerConfig;
use std::path::PathBuf;

fn print_usage() {
    println!("MyIDD Host Server");
    println!();
    println!("Usage:");
    println!("  myidd-server [options]");
    println!();
    println!("Modes:");
    println!("  --console            Run directly in console mode for testing/debugging (default)");
    println!(
        "  --service            Run as a Windows Service (invoked by Service Control Manager)"
    );
    println!(
        "  --agent              Run as interactive desktop agent (spawned by Windows Service)"
    );
    println!("  --install-service    Install & start MyIddHostService (requires Administrator)");
    println!("  --uninstall-service  Stop & remove MyIddHostService (requires Administrator)");
    println!("  --recover-displays   Immediately recover physical monitors, unplug MyIDD, and exit");
    println!();
    println!("Options:");
    println!("  --port <PORT>        Override TCP listen port (default: 19800)");
    println!("  --config <PATH>      Path to config.json (default: next to executable)");
    println!("  -h, --help           Show this help");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut mode = "console";
    let mut port_override: Option<u16> = None;
    let mut config_path: Option<PathBuf> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--console" => mode = "console",
            "--service" => mode = "service",
            "--agent" => mode = "agent",
            "--install-service" => mode = "install",
            "--uninstall-service" => mode = "uninstall",
            "--recover-displays" => mode = "recover",
            "--port" => {
                if i + 1 < args.len() {
                    port_override = args[i + 1].parse().ok();
                    i += 1;
                }
            }
            "--config" => {
                if i + 1 < args.len() {
                    config_path = Some(PathBuf::from(&args[i + 1]));
                    i += 1;
                }
            }
            "-h" | "--help" => {
                print_usage();
                return;
            }
            other => {
                eprintln!("Unknown argument: {}", other);
                print_usage();
                std::process::exit(1);
            }
        }
        i += 1;
    }

    let cfg_path = config_path
        .clone()
        .unwrap_or_else(ServerConfig::default_config_path);

    let result = match mode {
        "install" => service::install_service(config_path),
        "uninstall" => service::uninstall_service(),
        "recover" => {
            display::restore_displays_on_shutdown();
            Ok(())
        }
        "service" => service::run_windows_service(cfg_path),
        "agent" => service::run_agent(cfg_path),
        _ => server::run_server(cfg_path, port_override, false, None),
    };

    if let Err(e) = result {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }
}
