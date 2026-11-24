---
title: 間接ディスプレイドライバー
description: UMDF 2.x + IddCx 1.4 仮想ディスプレイドライバーのビルドとインストール
---

# 間接ディスプレイドライバー（`driver/`）

本物の Windows **UMDF 2.x + IddCx 1.4** 仮想ディスプレイドライバー（`Root\MyIddDisplay`）です。ランタイムの名前付きパイプ制御インターフェース（`\\.\pipe\MyIddDriverCtrl`）を備えており、`myidd-server` はこれを使って仮想モニターを動的に接続/切断し、表示モードを設定します。

## ビルド & インストール

!!! warning "Windows Driver Kit (WDK 10) が必要"

    GitHub Actions のランナーには WDK がないため、ドライバーはローカルでビルドしてください。

1. Visual Studio 2022 の Windows SDK に一致する **Windows Driver Kit (WDK 10)** をインストールします。
2. Visual Studio 2022 で `driver/MyIddDriver.vcxproj` を開き、**Release | x64** でビルドします。
3. インストーラースクリプトを**管理者**として実行します:

```powershell
cd driver\scripts
.\install_driver.ps1 -EnableTestSigning
```

## 動作

- ドライバーは `myidd-server` からのパイプコマンドで仮想モニターを plug/unplug し、解像度・リフレッシュレートを設定します。
- クライアント接続時やヘッドレス検出時に、サーバーが自動で仮想ディスプレイを管理します（クライアントの仮想ディスプレイモード設定に従います）。

!!! tip "ドライバーがなくても動作する"

    IDD ドライバーが未インストールの場合でも、`myidd-server` は正常に起動し、アクティブな物理ディスプレイや既存の仮想ディスプレイをキャプチャします。ヘッドレス PC で仮想モニターが必要な場合のみインストールしてください。
