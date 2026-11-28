---
title: CI / 發布
description: GitHub Actions 工作流程（CI、Release、crates.io 發布）
---

# CI / 發布

| 工作流程 | 觸發條件 | 內容 |
|---|---|---|
| [CI](https://github.com/.github/workflows/ci.yml) | push / pull_request | `cargo check` → `cargo test` → `cargo build --release`，用戶端依賴同步與匯入檢查 |
| [Release](https://github.com/.github/workflows/release.yml) | push `v*` 標籤 | 測試 → 發行建置 → 發布 GitHub Release → crates.io 發布 |
| [Docs](https://github.com/.github/workflows/docs.yml) | push（`docs/` 變更時） | 以 Zensical 建置文件並部署至 GitHub Pages |

## CI（`.github/workflows/ci.yml`）

- **server** 工作（`windows-latest`）：`cargo check --all-targets` → `cargo test --all-targets` → `cargo build --release`，並上傳建置產物
- **client** 工作：`uv sync` + `import client_app` 煙霧測試

## 發布（`.github/workflows/release.yml`）

推送標籤即觸發自動發布：

```bash
git tag v0.1.0
git push origin v0.1.0
```

1. 測試與發行建置（Windows x64）
2. 打包 `myidd-server-vX.Y.Z-x64.zip`
3. 建立 GitHub Release（自動產生發行說明；標籤含 `-` 時標記為預發布）
4. 發布至 crates.io — 僅在已設定 `CRATES_IO_TOKEN` secret 時執行
