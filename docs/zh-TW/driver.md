---
title: 間接顯示驅動程式
description: UMDF 2.x + IddCx 1.4 虛擬顯示驅動程式的建置與安裝
---

# 間接顯示驅動程式（`driver/`）

真正的 Windows **UMDF 2.x + IddCx 1.4** 虛擬顯示驅動程式（`Root\MyIddDisplay`），具備執行時期具名管道控制介面（`\\.\pipe\MyIddDriverCtrl`），供 `myidd-server` 動態插拔虛擬螢幕與設定顯示模式。

## 建置與安裝

!!! warning "需要 Windows Driver Kit (WDK 10)"

    GitHub Actions 執行環境不包含 WDK，驅動程式必須在本機建置。

1. 在 Visual Studio 2022 中安裝與您的 Windows SDK 相符的 **Windows Driver Kit (WDK 10)**。
2. 在 Visual Studio 2022 開啟 `driver/MyIddDriver.vcxproj`，並以 **Release | x64** 建置。
3. 以**系統管理員**身分執行安裝指令碼：

```powershell
cd driver\scripts
.\install_driver.ps1 -EnableTestSigning
```

## 運作方式

- 驅動程式接收來自 `myidd-server` 的管道命令，插拔虛擬螢幕並設定解析度/更新率。
- 伺服器會在用戶端連線或偵測到 headless 時自動管理虛擬顯示器（依用戶端的虛擬顯示模式設定）。

!!! tip "沒有驅動程式也能運作"

    若尚未安裝 IDD 驅動程式，`myidd-server` 仍可正常執行，並擷取目前作用中的實體螢幕或既有的虛擬螢幕。只有在 headless PC 上需要虛擬螢幕時才需安裝。
