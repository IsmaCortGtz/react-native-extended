# Current Project State

Compact snapshot for cold-start and cross-agent/model handoffs. Update at the start and end of every session.

- **Last updated**: `2026-12-26`
- **Active plan**: `0001-core-architecture-mvp.md` (`agent_docs/plans/0001-core-architecture-mvp.md`)
- **Current phase**: Phase 4 — React Native New Architecture Native Integration (iOS and Android) (`pending`)
- **Active plan progress**: `20/28 steps`
- **In progress (`in_progress`)**: None (Phase 3 completed)
- **Blockers / Open questions**: None (see `agent_docs/memory/open_questions.md`)

## Recommended Next Actions

1. Start `0001/P4.1`: safe C FFI layer in `crates/rnx-ffi` for streaming validation from `file://` paths, progress/abort callbacks, and background-thread WASM execution.
2. Follow with `0001/P4.2`: CxxTurboModule / JSI bridge in `packages/react-native-extended`.

## Verified Local Toolchain (`2026-12-26`)

- **OS**: Linux
- **Node**: `v24.21.0`
- **JS package managers**: `pnpm 11.22.0` (preferred), `yarn 1.22.22`
- **Git**: `2.39.5` (initialized on branch `main`, no commits yet)
- **Rust**: `rustc 1.93.0`, `cargo 1.93.0`
- **Installed Rust targets**: `x86_64-unknown-linux-gnu`, `x86_64-pc-windows-gnu`, `wasm32-unknown-unknown`
- **Web WASM tooling**: `wasm-bindgen-cli 0.2.131`, Google Chrome `159.0.8154.112` (headless via `playwright-core`)
- **Pending targets (install when reaching Phase 4)**:
  - `aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android` + Android NDK (Phase 4)
  - Apple iOS targets + `.xcframework` via macOS/CI (Phase 4)
