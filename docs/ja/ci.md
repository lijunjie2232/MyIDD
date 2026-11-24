---
title: CI / リリース
description: GitHub Actions ワークフロー（CI、リリース、crates.io publish）の説明
---

# CI / リリース

| ワークフロー | トリガー | 内容 |
|---|---|---|
| [CI](https://github.com/.github/workflows/ci.yml) | push / pull_request | `cargo check` → `cargo test` → `cargo build --release`、クライアントの依存同期 & インポート検証 |
| [Release](https://github.com/.github/workflows/release.yml) | `v*` タグ push | テスト → リリースビルド → GitHub Release 公開 → crates.io publish |
| [Docs](https://github.com/.github/workflows/docs.yml) | push（`docs/` 変更時） | Zensical でドキュメントをビルドし GitHub Pages へデプロイ |

## CI（`.github/workflows/ci.yml`）

- **server** ジョブ（`windows-latest`）: `cargo check --all-targets` → `cargo test --all-targets` → `cargo build --release`、ビルド成果物をアーティファクトとしてアップロード
- **client** ジョブ: `uv sync` + `import client_app` のスモークテスト

## リリース（`.github/workflows/release.yml`）

タグを切ると自動でリリースされます:

```bash
git tag v0.1.0
git push origin v0.1.0
```

1. テスト & リリースビルド（Windows x64）
2. `myidd-server-vX.Y.Z-x64.zip` をパッケージ化
3. GitHub Release を作成（リリースノート自動生成、タグに `-` を含む場合はプレリリース扱い）
4. crates.io への publish — `CRATES_IO_TOKEN` シークレットが設定されている場合のみ実行
