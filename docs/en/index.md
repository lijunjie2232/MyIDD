---
title: Home
description: MyIDD — LAN Indirect Display Driver, Host Service & Remote Control Client
---

# MyIDD

**MyIDD** is a separated 3-part Windows LAN remote display & mouse/keyboard control system inspired by Parsec, designed to work on Windows PCs **with or without a physical monitor**.

## Architecture

```
my_idd/
├── driver/   # C++ UMDF 2.x + IddCx 1.4 Indirect Display Driver (virtual monitor)
├── server/   # Rust Host Server & Windows Service (capture, topology, SendInput, LAN server)
└── client/   # Python (PySide6) GUI Client (live view, input forwarding, remote host config)
```

## Components

| Component | Language | Role |
|---|---|---|
| [Host Server](server.md) | Rust | Screen capture, JPEG streaming, input injection, Windows Service |
| [Client](client.md) | Python (PySide6) | Live view, mouse/keyboard forwarding, remote configuration |
| [Display Driver](driver.md) | C++ (UMDF + IddCx) | Dynamic plug/unplug of a virtual monitor for headless PCs |

## Highlights

- **Headless support** — plug a virtual display and control a PC without any physical monitor
- **LAN auto-discovery** — hosts are found via UDP broadcast (port `19801`)
- **Accurate input mapping** — multi-monitor virtual-desktop coordinates (`MOUSEEVENTF_VIRTUALDESK`) hit the exact pixel
- **Flexible screen layout** — secondary/primary/mirror roles, 720p–4K, 30/60/120 Hz
- **Windows Service** — survives Session 0 isolation and works across user logins

## Quick start

!!! example "Shortest path"

    1. Build & install `driver/` (only needed for headless operation)
    2. On the host: run `myidd-server.exe` or install it as a Windows Service
    3. On the client: `uv run python client_app.py`, then click **Scan LAN**

See the individual pages: [Host Server](server.md) · [Client](client.md) · [Display Driver](driver.md)
