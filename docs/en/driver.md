---
title: Indirect Display Driver
description: Building and installing the UMDF 2.x + IddCx 1.4 virtual display driver
---

# Indirect Display Driver (`driver/`)

A real Windows **UMDF 2.x + IddCx 1.4** virtual display driver (`Root\MyIddDisplay`) with a runtime named-pipe control interface (`\\.\pipe\MyIddDriverCtrl`) used by `myidd-server` to dynamically plug/unplug the virtual monitor and set display modes.

## Build & install

!!! warning "Requires Windows Driver Kit (WDK 10)"

    GitHub Actions runners do not include the WDK, so the driver must be built locally.

1. Install **Windows Driver Kit (WDK 10)** matching your Windows SDK in Visual Studio 2022.
2. Open `driver/MyIddDriver.vcxproj` in Visual Studio 2022 and build **Release | x64**.
3. Run the installer script as **Administrator**:

```powershell
cd driver\scripts
.\install_driver.ps1 -EnableTestSigning
```

## How it works

- The driver receives pipe commands from `myidd-server` to plug/unplug the virtual monitor and set resolution/refresh rate.
- The server manages the virtual display automatically on client connect or headless detection (following the client's Virtual Display Mode setting).

!!! tip "Works without the driver"

    If the IDD driver is not yet installed, `myidd-server` still runs normally and captures any active physical or existing virtual display. Install it only when you need a virtual monitor on a headless PC.
