---
title: 用戶端
description: Python (PySide6) GUI 用戶端的執行方式與遠端主機設定
---

# 用戶端（`client/`）

以 Python + PySide6 撰寫的 GUI 用戶端，提供即時畫面顯示、滑鼠/鍵盤輸入轉發與遠端主機設定。

## 執行

使用 [uv](https://docs.astral.sh/uv/)：

```powershell
cd client
uv sync
uv run python client_app.py
```

!!! note "需求"

    Python 3.11 以上。PySide6 會由 `uv sync` 自動安裝。

## 功能

### 區網自動探索

點擊 **Scan LAN** 按鈕搜尋 UDP 連接埠 `19801` 的廣播，或直接輸入主機 IP 與連接埠（預設 `19800`）。

### 滑鼠與鍵盤控制

- 精確的多螢幕虛擬桌面座標映射（`MOUSEEVENTF_VIRTUALDESK`）— 在副螢幕上點擊可命中確切的像素位置
- 滾輪事件轉發
- 完整的 Windows VK 鍵盤轉發

### 遠端主機設定（`Host Config` 按鈕）

| 類別 | 選項 |
|---|---|
| 虛擬顯示模式 | `Auto when headless`（預設）/ `Always On` / `Plug on Client Connect` / `Disabled` |
| 多螢幕角色 | `Secondary / Sub Screen`（多螢幕時的預設值）/ `Primary` / `Virtual Only` / `Mirror` |
| 副螢幕位置 | `Right`（預設）/ `Left` / `Top` / `Bottom` |
| 目標螢幕 | 自動或指定螢幕 |
| 解析度 | `720p`–`4K` / `Native` |
| 更新率 | `30` / `60` / `120 Hz` |
| 串流設定 | FPS `5–60`、JPEG 品質 `25–98`、縮放 `50%`/`75%`/`100%`、遠端游標顯示 |
| 輸入與安全性 | 滑鼠/鍵盤啟用開關、主機名稱、選用的 PIN |
