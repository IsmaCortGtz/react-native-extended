# Current Project State

Compact snapshot for cold-start and cross-agent/model handoffs. Update at the start and end of every session.

- **Last updated**: `2026-12-29`
- **Active plan**: `0004-streaming-native-and-opfs-downloads.md` (`agent_docs/plans/0004-streaming-native-and-opfs-downloads.md`) — `done`
- **Current phase**: Completed streaming native (iOS URLSession, Android HttpURLConnection) and Web OPFS downloads with zero HTTP/TLS dependencies in Rust
- **Active plan progress**: `7/7 steps` (Plan `0001`: `28/28` done; Plan `0002`: `4/4` done; Plan `0003`: `8/8` done; Plan `0004`: `7/7` done)
- **In progress (`in_progress`)**: None
- **Blockers / Open questions**: None (see `agent_docs/memory/open_questions.md`)

## Recommended Next Actions

1. Bump package/crate versions (`0.1.2` or `0.2.0`) in a dedicated release commit and push the annotated tag to trigger `.github/workflows/release.yml` (which now builds Android `librnx_ffi.a` with 16 KB page size and iOS `RnxFfi.xcframework`, bundles them into the npm tarball, and runs `check-publish.mjs --require-native`).
2. Verify end-to-end on real Android/iOS devices/emulators in CartoRidge (`pnpm android` + `pnpm ios`) with `fixtures/sample-realm/dist/sample-realm.zip`.
3. Enable **GitHub Pages → Source: GitHub Actions** if not yet enabled to deploy VitePress docs via `.github/workflows/docs.yml`.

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
