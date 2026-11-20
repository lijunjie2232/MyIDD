# MyIDD — LAN Indirect Display Driver, Host Service & Remote Control Client

**Documentation language:** [![English](https://img.shields.io/badge/docs-English-blue?style=flat-square)](README.en-US.md) [![繁體中文](https://img.shields.io/badge/docs-繁體中文-red?style=flat-square)](README.zh-TW.md) [![日本語](https://img.shields.io/badge/docs-%E6%97%A5%E6%9C%AC%E8%AA%9E-brightgreen?style=flat-square)](README.md)

A separated 3-part Windows LAN remote display & mouse/keyboard control system inspired by Parsec, designed to work on Windows PCs **with or without a physical monitor**.

## Architecture

```
my_idd/
├── driver/   # C++ UMDF 2.x + IddCx 1.4 Indirect Display Driver (virtual monitor)
├── server/   # Rust Host Server & Windows Service (capture, display topology, SendInput, LAN server)
└── client/   # Python (PySide6) GUI Client (live view, mouse/keyboard forwarding, remote host config)
```

---

## 1. Host Server (`server/`)

Written in Rust and compiles to a single standalone Windows binary (`myidd-server.exe`).

### Build
```powershell
cd server
cargo build --release
```

### Run Directly (Test & Debug Mode)
```powershell
.\target\release\myidd-server.exe --console
# Optional flags:
#   --port 19800
#   --config .\config.json
```

### Install & Run as a Windows Service (Production)
Run from an **Administrator** PowerShell prompt:
```powershell
.\target\release\myidd-server.exe --install-service
```
- Registers `MyIddHostService` (`AUTO_START`).
- Handles **Windows Session 0 isolation** by supervising and spawning `myidd-server.exe --agent` inside the active interactive console session (`WTSGetActiveConsoleSessionId` + `CreateProcessAsUserW`), so desktop capture and `SendInput` work reliably across user logins.
- To remove the service:
```powershell
.\target\release\myidd-server.exe --uninstall-service
```

---

## 2. Client (`client/`)

Written in Python with PySide6.

### Run
```powershell
cd client
uv sync
uv run python client_app.py
```

### Features
- **LAN Auto-Discovery**: Click **Scan LAN** (UDP port `19801`) or enter the host IP & port (`19800`) directly.
- **Mouse & Keyboard Control**: Accurate multi-monitor virtual-desktop coordinate mapping (`MOUSEEVENTF_VIRTUALDESK`) so clicking on a secondary/sub screen hits the exact pixel, plus wheel and full Windows VK keyboard forwarding.
- **Remote Host Config (`Host Config` button)**:
  - **Virtual Display Mode**: `Auto when headless` (default), `Always On`, `Plug on Client Connect`, `Disabled`.
  - **Multi-Screen Role**: `Secondary / Sub Screen` (**default** when multiple monitors exist), `Primary`, `Virtual Only`, `Mirror`.
  - **Sub-Screen Position**: `Right` (default), `Left`, `Top`, `Bottom`.
  - **Target Monitor**, **Resolution** (`720p`–`4K` / `Native`), **Refresh Rate** (`30`/`60`/`120 Hz`).
  - **Stream Settings**: FPS (`5–60`), JPEG Quality (`25–98`), Scale (`50%`/`75%`/`100%`), Remote Cursor toggle.
  - **Input & Security**: Mouse/Keyboard enable toggles, Host Name, optional PIN.

---

## 3. Indirect Display Driver (`driver/`)

A real Windows **UMDF 2.x + IddCx 1.4** virtual display driver (`Root\MyIddDisplay`) with a runtime named-pipe control interface (`\\.\pipe\MyIddDriverCtrl`) used by `myidd-server` to dynamically plug/unplug the virtual monitor and set modes.

### Build & Install (Requires Windows Driver Kit — WDK 10)
1. Install **Windows Driver Kit (WDK 10)** matching your Windows SDK in Visual Studio 2022.
2. Open `driver/MyIddDriver.vcxproj` in Visual Studio 2022 and build **Release | x64**.
3. Run the installer script as **Administrator**:
```powershell
cd driver\scripts
.\install_driver.ps1 -EnableTestSigning
```
*(If the IDD driver is not yet installed, `myidd-server` still runs normally and captures any active physical or existing virtual display.)*

---

## CI / Release

| Workflow | Trigger | Steps |
|---|---|---|
| [CI](.github/workflows/ci.yml) | push / pull_request | `cargo check` → `cargo test` → `cargo build --release` |
| [Release](.github/workflows/release.yml) | `v*` tag push | Test → release build → publish GitHub Release → publish to crates.io |

To cut a release:
```bash
git tag v0.1.0
git push origin v0.1.0
```
