---
title: Host Server
description: Building and running the Rust host server (myidd-server.exe) and installing it as a Windows Service
---

# Host Server (`server/`)

Written in Rust and compiles to a single standalone Windows binary (`myidd-server.exe`).

- Screen capture & JPEG streaming
- Display topology control (primary / secondary / mirror)
- Mouse/keyboard injection via `SendInput`
- TCP server (default port `19800`) & UDP LAN discovery (port `19801`)

## Build

```powershell
cd server
cargo build --release
```

!!! note "Requirements"

    Rust (stable, `x86_64-pc-windows-msvc` toolchain). There are no external DLL dependencies — the output is a self-contained single binary.

## Run directly (test & debug)

```powershell
.\target\release\myidd-server.exe --console
```

| Flag | Default | Description |
|---|---|---|
| `--port <PORT>` | `19800` | TCP listen port |
| `--config <PATH>` | auto | Path to `config.json` |

## Install & run as a Windows Service (production)

Run from an **Administrator** PowerShell prompt:

```powershell
.\target\release\myidd-server.exe --install-service
```

- Registers `MyIddHostService` (`AUTO_START`).
- To handle **Windows Session 0 isolation**, it supervises and spawns `myidd-server.exe --agent` inside the active interactive console session (`WTSGetActiveConsoleSessionId` + `CreateProcessAsUserW`), so desktop capture and `SendInput` work reliably across user logins.

To remove the service:

```powershell
.\target\release\myidd-server.exe --uninstall-service
```

!!! warning "Troubleshooting"

    If capture/input does not work in service mode, verify that the agent is spawned correctly into the interactive session. It is recommended to first validate the same configuration with `--console` mode.
