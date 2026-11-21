# MyIDD — 區網間接顯示驅動程式、主機服務與遠端控制用戶端

**文件語言：** [![English](https://img.shields.io/badge/docs-English-blue?style=flat-square)](README.en-US.md) [![繁體中文](https://img.shields.io/badge/docs-繁體中文-red?style=flat-square)](README.zh-TW.md) [![日本語](https://img.shields.io/badge/docs-%E6%97%A5%E6%9C%AC%E8%AA%9E-brightgreen?style=flat-square)](README.md)

一套受 Parsec 啟發、拆分為三個部分的 Windows 區網（LAN）遠端顯示與滑鼠/鍵盤控制系統，設計目標是讓 Windows PC **無論有無實體螢幕**皆可運作。

## 架構

```
my_idd/
├── driver/   # C++ UMDF 2.x + IddCx 1.4 間接顯示驅動程式（虛擬螢幕）
├── server/   # Rust 主機伺服器與 Windows 服務（擷取、顯示拓撲、SendInput、區網伺服器）
└── client/   # Python (PySide6) GUI 用戶端（即時畫面、滑鼠/鍵盤轉發、遠端主機設定）
```

---

## 1. 主機伺服器（`server/`）

以 Rust 撰寫，編譯為單一獨立的 Windows 執行檔（`myidd-server.exe`）。

### 建置
```powershell
cd server
cargo build --release
```

### 直接執行（測試與除錯模式）
```powershell
.\target\release\myidd-server.exe --console
# 選用參數:
#   --port 19800
#   --config .\config.json
```

### 安裝並以 Windows 服務執行（正式環境）
請在**系統管理員** PowerShell 中執行：
```powershell
.\target\release\myidd-server.exe --install-service
```
- 註冊 `MyIddHostService`（`AUTO_START`）。
- 透過在作用中的互動式主控台工作階段內（`WTSGetActiveConsoleSessionId` + `CreateProcessAsUserW`）監管並啟動 `myidd-server.exe --agent`，處理 **Windows Session 0 隔離**問題，因此無論使用者登入狀態為何，桌面擷取與 `SendInput` 都能穩定運作。
- 移除服務：
```powershell
.\target\release\myidd-server.exe --uninstall-service
```

---

## 2. 用戶端（`client/`）

以 Python + PySide6 撰寫。

### 執行
```powershell
cd client
uv sync
uv run python client_app.py
```

### 功能
- **區網自動探索**：點擊 **Scan LAN**（UDP 連接埠 `19801`），或直接輸入主機 IP 與連接埠（`19800`）。
- **滑鼠與鍵盤控制**：精確的多螢幕虛擬桌面座標映射（`MOUSEEVENTF_VIRTUALDESK`），在副螢幕上點擊可命中確切的像素位置；同時支援滾輪與完整的 Windows VK 鍵盤轉發。
- **遠端主機設定（`Host Config` 按鈕）**：
  - **虛擬顯示模式**：`Auto when headless`（預設）、`Always On`、`Plug on Client Connect`、`Disabled`。
  - **多螢幕角色**：`Secondary / Sub Screen`（存在多台螢幕時的**預設值**）、`Primary`、`Virtual Only`、`Mirror`。
  - **副螢幕位置**：`Right`（預設）、`Left`、`Top`、`Bottom`。
  - **目標螢幕**、**解析度**（`720p`–`4K` / `Native`）、**更新率**（`30`/`60`/`120 Hz`）。
  - **串流設定**：FPS（`5–60`）、JPEG 品質（`25–98`）、縮放（`50%`/`75%`/`100%`）、遠端游標顯示。
  - **輸入與安全性**：滑鼠/鍵盤啟用開關、主機名稱、選用的 PIN。

---

## 3. 間接顯示驅動程式（`driver/`）

真正的 Windows **UMDF 2.x + IddCx 1.4** 虛擬顯示驅動程式（`Root\MyIddDisplay`），具備執行時期具名管道控制介面（`\\.\pipe\MyIddDriverCtrl`），供 `myidd-server` 動態插拔虛擬螢幕與設定顯示模式。

### 建置與安裝（需要 Windows Driver Kit — WDK 10）
1. 在 Visual Studio 2022 中安裝與您的 Windows SDK 相符的 **Windows Driver Kit (WDK 10)**。
2. 在 Visual Studio 2022 開啟 `driver/MyIddDriver.vcxproj`，並以 **Release | x64** 建置。
3. 以**系統管理員**身分執行安裝指令碼：
```powershell
cd driver\scripts
.\install_driver.ps1 -EnableTestSigning
```
*（若尚未安裝 IDD 驅動程式，`myidd-server` 仍可正常執行，並擷取目前作用中的實體螢幕或既有的虛擬螢幕。）*

---

## CI / 發布

| 工作流程 | 觸發條件 | 內容 |
|---|---|---|
| [CI](.github/workflows/ci.yml) | push / pull_request | `cargo check` → `cargo test` → `cargo build --release` |
| [Release](.github/workflows/release.yml) | push `v*` 標籤 | 測試 → 發行建置 → 發布 GitHub Release → 發布至 crates.io |

發布版本的方式：
```bash
git tag v0.1.0
git push origin v0.1.0
```
