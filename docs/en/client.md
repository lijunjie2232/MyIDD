---
title: Client
description: Running the Python (PySide6) GUI client and configuring the remote host
---

# Client (`client/`)

A GUI client written in Python + PySide6. It shows the live view, forwards mouse/keyboard input, and configures the remote host.

## Run

Using [uv](https://docs.astral.sh/uv/):

```powershell
cd client
uv sync
uv run python client_app.py
```

!!! note "Requirements"

    Python 3.11+. PySide6 is installed automatically by `uv sync`.

## Features

### LAN auto-discovery

Click **Scan LAN** to search UDP port `19801` broadcasts, or enter the host IP & port (default `19800`) directly.

### Mouse & keyboard control

- Accurate multi-monitor virtual-desktop coordinate mapping (`MOUSEEVENTF_VIRTUALDESK`) — clicks on a secondary/sub screen hit the exact pixel
- Wheel event forwarding
- Full Windows VK keyboard forwarding

### Remote host config (`Host Config` button)

| Category | Options |
|---|---|
| Virtual Display Mode | `Auto when headless` (default) / `Always On` / `Plug on Client Connect` / `Disabled` |
| Multi-Screen Role | `Secondary / Sub Screen` (default with multiple monitors) / `Primary` / `Virtual Only` / `Mirror` |
| Sub-Screen Position | `Right` (default) / `Left` / `Top` / `Bottom` |
| Target Monitor | Auto or a specific monitor |
| Resolution | `720p`–`4K` / `Native` |
| Refresh Rate | `30` / `60` / `120 Hz` |
| Stream Settings | FPS `5–60`, JPEG quality `25–98`, scale `50%`/`75%`/`100%`, remote cursor toggle |
| Input & Security | Mouse/keyboard enable toggles, host name, optional PIN |
