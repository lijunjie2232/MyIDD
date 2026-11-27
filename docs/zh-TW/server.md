---
title: 主機伺服器
description: Rust 主機伺服器（myidd-server.exe）的建置、執行與 Windows 服務安裝
---

# 主機伺服器（`server/`）

以 Rust 撰寫，編譯為單一獨立的 Windows 執行檔（`myidd-server.exe`）。

- 畫面擷取 & JPEG 串流
- 顯示拓撲控制（主螢幕 / 副螢幕 / 鏡像）
- 透過 `SendInput` 注入滑鼠/鍵盤
- TCP 伺服器（預設連接埠 `19800`）& UDP 區網探索（連接埠 `19801`）

## 建置

```powershell
cd server
cargo build --release
```

!!! note "需求"

    Rust（stable，`x86_64-pc-windows-msvc` 工具鏈）。沒有外部 DLL 相依性，輸出為自包含的單一執行檔。

## 直接執行（測試與除錯）

```powershell
.\target\release\myidd-server.exe --console
```

| 參數 | 預設值 | 說明 |
|---|---|---|
| `--port <PORT>` | `19800` | TCP 監聽連接埠 |
| `--config <PATH>` | 自動 | `config.json` 的路徑 |

## 安裝並以 Windows 服務執行（正式環境）

請在**系統管理員** PowerShell 中執行：

```powershell
.\target\release\myidd-server.exe --install-service
```

- 註冊 `MyIddHostService`（`AUTO_START`）。
- 為處理 **Windows Session 0 隔離**，會在作用中的互動式主控台工作階段內（`WTSGetActiveConsoleSessionId` + `CreateProcessAsUserW`）監管並啟動 `myidd-server.exe --agent`，因此無論使用者登入狀態為何，桌面擷取與 `SendInput` 都能穩定運作。

移除服務：

```powershell
.\target\release\myidd-server.exe --uninstall-service
```

!!! warning "疑難排解"

    若服務模式下擷取/輸入無法運作，請確認代理程式已正確啟動至互動工作階段。建議先用 `--console` 模式驗證相同的設定。
