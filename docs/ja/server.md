---
title: ホストサーバー
description: Rust 製ホストサーバー（myidd-server.exe）のビルド、実行、Windows サービスへの登録
---

# ホストサーバー（`server/`）

Rust で書かれており、単一のスタンドアロン Windows バイナリ（`myidd-server.exe`）にコンパイルされます。

- 画面キャプチャ & JPEG ストリーミング
- ディスプレイトポロジ制御（プライマリ / サブ / ミラー）
- `SendInput` によるマウス/キーボード注入
- TCP サーバー（既定ポート `19800`）& UDP LAN 検出（ポート `19801`）

## ビルド

```powershell
cd server
cargo build --release
```

!!! note "要件"

    Rust（stable, `x86_64-pc-windows-msvc` ツールチェイン）。外部 DLL 依存はなく、出力は自己完結する単一バイナリです。

## 直接実行（テスト & デバッグ）

```powershell
.\target\release\myidd-server.exe --console
```

| フラグ | 既定値 | 説明 |
|---|---|---|
| `--port <PORT>` | `19800` | TCP リッスンポート |
| `--config <PATH>` | 自動 | `config.json` のパス |

## Windows サービスとして実行（本番環境）

**管理者**権限の PowerShell から実行してください:

```powershell
.\target\release\myidd-server.exe --install-service
```

- `MyIddHostService`（`AUTO_START`）を登録します。
- **Session 0 分離**への対策として、アクティブな対話コンソールセッション内（`WTSGetActiveConsoleSessionId` + `CreateProcessAsUserW`）で `myidd-server.exe --agent` を監視・起動するため、デスクトップキャプチャと `SendInput` はユーザーのログイン/ログオフに関係なく動作します。

サービスの削除:

```powershell
.\target\release\myidd-server.exe --uninstall-service
```

!!! warning "注意"

    サービスモードでキャプチャ/入力が機能しない場合は、エージェントが対話セッションに正しくスポーンされているか確認してください。`--console` モードで同じ設定が動くかを先に検証するのがおすすめです。
