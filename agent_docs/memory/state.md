# Current Project State

Compact snapshot for cold-start and cross-agent/model handoffs. Update at the start and end of every session.

- **Last updated**: `2026-12-26`
- **Active plan**: `0002-docs-and-publishing.md` (`agent_docs/plans/0002-docs-and-publishing.md`) — `done`
- **Current phase**: Ready for GitHub Pages activation & `v0.1.0` release
- **Active plan progress**: `4/4 steps` (Plan `0001`: `28/28` done; Plan `0002`: `4/4` done)
- **In progress (`in_progress`)**: None
- **Blockers / Open questions**: None (see `agent_docs/memory/open_questions.md`)

## Recommended Next Actions

1. Enable **GitHub Pages → Source: GitHub Actions** in repository settings and push `main` to deploy the VitePress site via `.github/workflows/docs.yml`.
2. Create the GitHub `release` environment, bootstrap the initial manual publish for each new npm package and crate, link **OIDC Trusted Publishing** on npmjs.com and crates.io (`release.yml`, environment `release`), and test `.github/workflows/release.yml` with `dry_run: true` before pushing tag `v0.1.0`.
3. Optional: run real device/emulator QA with `examples/rn-app/` after adding Android Rust targets and building `RnxFfi.xcframework` on macOS/CI.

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
