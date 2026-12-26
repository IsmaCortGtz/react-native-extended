# Current Project State

Compact snapshot for cold-start and cross-agent/model handoffs. Update at the start and end of every session.

- **Last updated**: `2026-12-26`
- **Active plan**: `0001-core-architecture-mvp.md` (`agent_docs/plans/0001-core-architecture-mvp.md`)
- **Current phase**: Phase 5 — Lifecycle, Repository Protocol, Profiles, and DX (`pending`)
- **Active plan progress**: `24/28 steps`
- **In progress (`in_progress`)**: None (Phase 4 completed)
- **Blockers / Open questions**: None (see `agent_docs/memory/open_questions.md`)

## Recommended Next Actions

1. Start `0001/P5.1`: `ExtensionManager` and `ExtensionRegistry` (duplicate detection, atomic upgrades with rollback, anti-downgrade, permission upgrade diffs, `enable`/`disable`/`uninstall`).
2. Follow with `0001/P5.2`: `RepositoryClient` (`{{app}}`, `{{library}}`, `{{platform}}`, `{{appId}}`, custom templates, streaming downloads with pre-flight limits).

## Verified Local Toolchain (`2026-12-26`)

- **OS**: Linux
- **Node**: `v24.21.0`
- **JS package managers**: `pnpm 11.22.0` (preferred), `yarn 1.22.22`
- **Git**: `2.39.5` (branch `main`, local commits ahead of origin)
- **Rust**: `rustc 1.93.0`, `cargo 1.93.0`
- **Installed Rust targets**: `x86_64-unknown-linux-gnu`, `x86_64-pc-windows-gnu`, `wasm32-unknown-unknown`
- **Web WASM tooling**: `wasm-bindgen-cli 0.2.131`, Google Chrome `159.0.8154.112` (headless via `playwright-core`)
- **Native C/C++ & Android SDK**: `cc`, `c++`, `clang`, `cmake`, `java`, `ANDROID_HOME=/home/ismael/Android/Sdk` with NDKs `26.1.10909125`, `27.0.12077973`, `27.1.12297006`
- **Pending targets for full device builds / CI**:
  - `rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android` (for `pnpm build:android`)
  - Apple iOS targets + `.xcframework` via macOS/CI (`pnpm build:ios`)
