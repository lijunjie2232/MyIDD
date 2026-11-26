---
title: CI / Release
description: GitHub Actions workflows (CI, release, crates.io publish)
---

# CI / Release

| Workflow | Trigger | Steps |
|---|---|---|
| [CI](https://github.com/.github/workflows/ci.yml) | push / pull_request | `cargo check` → `cargo test` → `cargo build --release`, client dependency sync & import check |
| [Release](https://github.com/.github/workflows/release.yml) | `v*` tag push | Test → release build → publish GitHub Release → crates.io publish |
| [Docs](https://github.com/.github/workflows/docs.yml) | push (changes to `docs/`) | Build with Zensical and deploy to GitHub Pages |

## CI (`.github/workflows/ci.yml`)

- **server** job (`windows-latest`): `cargo check --all-targets` → `cargo test --all-targets` → `cargo build --release`, build artifact upload
- **client** job: `uv sync` + an `import client_app` smoke test

## Release (`.github/workflows/release.yml`)

Cutting a tag triggers an automated release:

```bash
git tag v0.1.0
git push origin v0.1.0
```

1. Test & release build (Windows x64)
2. Package `myidd-server-vX.Y.Z-x64.zip`
3. Create the GitHub Release (auto-generated notes; tags containing `-` are marked pre-release)
4. crates.io publish — only runs if the `CRATES_IO_TOKEN` secret is configured
