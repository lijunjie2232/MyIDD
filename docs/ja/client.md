---
title: クライアント
description: Python (PySide6) GUI クライアントの実行方法とリモートホスト設定
---

# クライアント（`client/`）

Python + PySide6 製の GUI クライアントです。ライブビューの表示、マウス/キーボード操作の転送、リモートホストの設定を行います。

## 実行

[uv](https://docs.astral.sh/uv/) を使用します:

```powershell
cd client
uv sync
uv run python client_app.py
```

!!! note "要件"

    Python 3.11 以上。PySide6 は `uv sync` で自動的にインストールされます。

## 機能

### LAN 自動検出

**Scan LAN** ボタンで UDP ポート `19801` のブロードキャストを検索するか、ホストの IP とポート（既定 `19800`）を直接入力します。

### マウス & キーボード操作

- マルチモニター仮想デスクトップの正確な座標マッピング（`MOUSEEVENTF_VIRTUALDESK`）— サブ画面上のクリックが正確なピクセルに反映されます
- ホイールイベントの転送
- 完全な Windows VK キーボード転送

### リモートホスト設定（`Host Config` ボタン）

| カテゴリ | 項目 | 選択肢 |
|---|---|---|
| 仮想ディスプレイモード | `Auto when headless`（既定） / `Always On` / `Plug on Client Connect` / `Disabled` | |
| マルチスクリーンの役割 | `Secondary / Sub Screen`（複数モニター時の既定） / `Primary` / `Virtual Only` / `Mirror` | |
| サブ画面の位置 | `Right`（既定） / `Left` / `Top` / `Bottom` | |
| ターゲットモニター | 自動 または特定のモニター | |
| 解像度 | `720p` 〜 `4K` / `Native` | |
| リフレッシュレート | `30` / `60` / `120 Hz` | |
| ストリーム設定 | FPS `5–60`、JPEG 品質 `25–98`、スケール `50%`/`75%`/`100%`、リモートカーソル表示 | |
| 入力 & セキュリティ | マウス/キーボード有効トグル、ホスト名、オプションの PIN | |
