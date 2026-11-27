---
title: 首頁
description: MyIDD — 區網間接顯示驅動程式、主機服務與遠端控制用戶端
---

# MyIDD

**MyIDD** 是一套受 Parsec 啟發、拆分為三個部分的 Windows 區網（LAN）遠端顯示與滑鼠/鍵盤控制系統，設計目標是讓 Windows PC **無論有無實體螢幕**皆可運作。

## 架構

```
my_idd/
├── driver/   # C++ UMDF 2.x + IddCx 1.4 間接顯示驅動程式（虛擬螢幕）
├── server/   # Rust 主機伺服器與 Windows 服務（擷取、拓撲、SendInput、區網伺服器）
└── client/   # Python (PySide6) GUI 用戶端（即時畫面、輸入轉發、遠端主機設定）
```

## 元件

| 元件 | 語言 | 職責 |
|---|---|---|
| [主機伺服器](server.md) | Rust | 畫面擷取、JPEG 串流、輸入注入、Windows 服務 |
| [用戶端](client.md) | Python (PySide6) | 即時畫面、滑鼠/鍵盤轉發、遠端設定 |
| [顯示驅動程式](driver.md) | C++ (UMDF + IddCx) | 為無螢幕（headless）PC 動態插拔虛擬螢幕 |

## 主要特色

- **Headless 支援** — 即使沒有實體螢幕，也能插入虛擬顯示器並遠端操作
- **區網自動探索** — 透過 UDP 廣播（連接埠 `19801`）自動找到主機
- **精確的輸入映射** — 多螢幕虛擬桌面座標（`MOUSEEVENTF_VIRTUALDESK`）可命中確切像素
- **彈性的畫面配置** — 副螢幕/主螢幕/鏡像角色、720p–4K、30/60/120 Hz
- **Windows 服務** — 穿越Session 0 隔離，跨使用者登入穩定運作

## 快速開始

!!! example "最短路徑"

    1. 建置並安裝 `driver/`（僅 headless 運作需要）
    2. 主機端：執行 `myidd-server.exe` 或安裝為 Windows 服務
    3. 用戶端：`uv run python client_app.py`，然後點擊 **Scan LAN**

詳見各頁面：[主機伺服器](server.md) · [用戶端](client.md) · [顯示驅動程式](driver.md)
