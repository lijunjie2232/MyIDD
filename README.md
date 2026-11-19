# MyIDD — LAN 間接ディスプレイドライバー・ホストサーバー & リモートコントロールクライアント

**ドキュメントの言語:** [![English](https://img.shields.io/badge/docs-English-blue?style=flat-square)](README.en-US.md) [![繁體中文](https://img.shields.io/badge/docs-繁體中文-red?style=flat-square)](README.zh-TW.md) [![日本語](https://img.shields.io/badge/docs-%E6%97%A5%E6%9C%AC%E8%AA%9E-brightgreen?style=flat-square)](README.md)

Parsec にインスパイアされた、3 つのコンポーネントから構成される Windows LAN 向けリモートディスプレイ & マウス/キーボード操作システムです。**物理モニターが接続されていない（ヘッドレス）Windows PC** でも動作するよう設計されています。

## アーキテクチャ

```
my_idd/
├── driver/   # C++ UMDF 2.x + IddCx 1.4 間接ディスプレイドライバー（仮想モニター）
├── server/   # Rust ホストサーバー & Windows サービス（キャプチャ、ディスプレイトポロジ、SendInput、LAN サーバー）
└── client/   # Python (PySide6) GUI クライアント（ライブビュー、マウス/キーボード転送、リモートホスト設定）
```

---

## 1. ホストサーバー（`server/`）

Rust で書かれており、単一のスタンドアロン Windows バイナリ（`myidd-server.exe`）にコンパイルされます。

### ビルド
```powershell
cd server
cargo build --release
```

### 直接実行（テスト & デバッグモード）
```powershell
.\target\release\myidd-server.exe --console
# オプションフラグ:
#   --port 19800
#   --config .\config.json
```

### Windows サービスとしてインストール & 実行（本番環境）
**管理者**権限の PowerShell から実行してください:
```powershell
.\target\release\myidd-server.exe --install-service
```
- `MyIddHostService`（`AUTO_START`）を登録します。
- **Windows Session 0 分離**に対応しており、アクティブな対話コンソールセッション内（`WTSGetActiveConsoleSessionId` + `CreateProcessAsUserW`）で `myidd-server.exe --agent` を監視・起動するため、ユーザーのログイン/ログオフに関係なくデスクトップキャプチャと `SendInput` が確実に動作します。
- サービスを削除するには:
```powershell
.\target\release\myidd-server.exe --uninstall-service
```

---

## 2. クライアント（`client/`）

Python + PySide6 で書かれています。

### 実行
```powershell
cd client
uv sync
uv run python client_app.py
```

### 機能
- **LAN 自動検出**: **Scan LAN**（UDP ポート `19801`）をクリック、またはホストの IP とポート（`19800`）を直接入力。
- **マウス & キーボード操作**: マルチモニター仮想デスクトップの正確な座標マッピング（`MOUSEEVENTF_VIRTUALDESK`）により、セカンダリ/サブ画面上のクリックが正確なピクセルに反映されます。ホイールおよび Windows VK キーボードの完全な転送にも対応。
- **リモートホスト設定（`Host Config` ボタン）**:
  - **仮想ディスプレイモード**: `Auto when headless`（デフォルト）、`Always On`、`Plug on Client Connect`、`Disabled`。
  - **マルチスクリーンの役割**: `Secondary / Sub Screen`（複数モニター存在時のデフォルト）、`Primary`、`Virtual Only`、`Mirror`。
  - **サブ画面の位置**: `Right`（デフォルト）、`Left`、`Top`、`Bottom`。
  - **ターゲットモニター**、**解像度**（`720p`–`4K` / `Native`）、**リフレッシュレート**（`30`/`60`/`120 Hz`）。
  - **ストリーム設定**: FPS（`5–60`）、JPEG 品質（`25–98`）、スケール（`50%`/`75%`/`100%`）、リモートカーソル表示。
  - **入力 & セキュリティ**: マウス/キーボードの有効トグル、ホスト名、オプションの PIN。

---

## 3. 間接ディスプレイドライバー（`driver/`）

本物の Windows **UMDF 2.x + IddCx 1.4** 仮想ディスプレイドライバー（`Root\MyIddDisplay`）で、ランタイムの名前付きパイプ制御インターフェース（`\\.\pipe\MyIddDriverCtrl`）を備えています。`myidd-server` はこれを使って仮想モニターを動的に接続/切断し、モードを設定します。

### ビルド & インストール（Windows Driver Kit — WDK 10 が必要）
1. Visual Studio 2022 の Windows SDK に一致する **Windows Driver Kit (WDK 10)** をインストールします。
2. Visual Studio 2022 で `driver/MyIddDriver.vcxproj` を開き、**Release | x64** でビルドします。
3. インストーラースクリプトを**管理者**として実行します:
```powershell
cd driver\scripts
.\install_driver.ps1 -EnableTestSigning
```
*（IDD ドライバーがまだインストールされていない場合でも、`myidd-server` は正常に動作し、アクティブな物理ディスプレイや既存の仮想ディスプレイをキャプチャします。）*

---

## CI / リリース

| ワークフロー | トリガー | 内容 |
|---|---|---|
| [CI](.github/workflows/ci.yml) | push / pull_request | `cargo check` → `cargo test` → `cargo build --release` |
| [Release](.github/workflows/release.yml) | `v*` タグ push | テスト → リリースビルド → GitHub Release 公開 → crates.io への publish |

タグを切ってリリースする場合:
```bash
git tag v0.1.0
git push origin v0.1.0
```
