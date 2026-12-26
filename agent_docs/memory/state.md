# Current Project State

Compact snapshot for cold-start and cross-agent/model handoffs. Update at the start and end of every session.

- **Last updated**: `2026-12-26`
- **Active plan**: `0001-core-architecture-mvp.md` (`agent_docs/plans/0001-core-architecture-mvp.md`)
- **Current phase**: Phase 1 — Rust Core: ZIP Validator, Security, and Manifest (`pending`)
- **Active plan progress**: `3/28 steps`
- **In progress (`in_progress`)**: None (Phase 0 completed)
- **Blockers / Open questions**: None (see `agent_docs/memory/open_questions.md`)

## Recommended Next Actions

1. Start `0001/P1.1`: data models (`Manifest`, `AssetEntry`, `FunctionEntry`, `ValidationLimits`, `SignaturePolicy`, `RnxError`) and strict SemVer validation in `crates/rnx-core`.
2. Follow with `0001/P1.2`: secure streaming ZIP reader/extractor with real decompressed byte counting and anti-Zip-Slip defenses.

## Verified Local Toolchain (`2026-12-26`)

- **OS**: Linux
- **Node**: `v24.21.0`
- **JS package managers**: `pnpm 11.22.0` (preferred), `yarn 1.22.22`
- **Git**: `2.39.5` (initialized on branch `main`, no commits yet)
- **Rust**: `rustc 1.93.0`, `cargo 1.93.0`
- **Installed Rust targets**: `x86_64-unknown-linux-gnu`, `x86_64-pc-windows-gnu`
- **Pending targets (install when reaching Phases 3-4)**:
  - `wasm32-unknown-unknown` (Phase 3 — `crates/rnx-wasm`)
  - `aarch64-linux-android`, `armv7-linux-androideabi`, `x86_64-linux-android` + Android NDK (Phase 4)
  - Apple iOS targets + `.xcframework` via macOS/CI (Phase 4)
