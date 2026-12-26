# Current Project State

Compact snapshot for cold-start and cross-agent/model handoffs. Update at the start and end of every session.

- **Last updated**: `2026-12-26`
- **Active plan**: `0001-core-architecture-mvp.md` (`agent_docs/plans/0001-core-architecture-mvp.md`)
- **Current phase**: Phase 0 — Specification and Monorepo Scaffolding (`pending`)
- **Active plan progress**: `0/28 steps`
- **In progress (`in_progress`)**: None (agent environment initialized)
- **Blockers / Open questions**: None (see `agent_docs/memory/open_questions.md`)

## Recommended Next Actions

1. Confirm with the user whether to create the initial docs commit (`docs(agent): initialize AGENTS.md and agent_docs system`).
2. Start `0001/P0.1`: formal specification for `manifest.json` (JSON Schema), `repository.json`, ABI (`rnx_alloc`/`rnx_dealloc` + `raw`/`msgpack`/`json` codecs), and typed error catalog.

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
