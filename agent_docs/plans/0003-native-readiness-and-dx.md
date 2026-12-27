# Plan 0003 — Native Readiness, Prebuilt Binaries Pipeline, Runtime Safety & DX Improvements

- **ID**: `0003`
- **Status**: `done`
- **Progress**: `8/8 steps`
- **Last updated**: `2026-12-27`
- **Related ADRs**: `ADR-001`, `ADR-003`, `ADR-007`, `ADR-008`, `ADR-009`, `ADR-010`
- **Open questions**: None

## Objective

Fix all critical P0/P1/P2 blockers preventing `react-native-extended` from building and running end-to-end on real Android, iOS, and React Native 0.89+ hosts: prebuilt Rust binaries pipeline (Option A, npm tarball with 16 KB Android page size), `__turboModuleProxy` discovery, Android `sandboxRoot` auto-initialization, two-phase native staging with byte support/promotion/cleanup, `shared_ptr` TurboModule lifetime safety, `HostCallContext`, async `onBeforeCommit`, dual ESM/CJS output without `export * as` or `.ts` in `.d.ts`, and CommonJS `react-native.config.js`.

## Steps

- [x] `P0.1`: Register Plan 0003 in `agent_docs/`
  - **Verification criteria**: `0003-native-readiness-and-dx.md` created, indexed in `plans/README.md`, and active in `memory/state.md`.
- [x] `P0.2`: Add Rust FFI two-phase byte staging, staged commit promotion, and staging cleanup (`crates/rnx-ffi`)
  - **Verification criteria**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` pass; headers match byte-for-byte.
- [x] `P0.3`: Harden C++ bridge/TurboModule lifetime (`shared_ptr`), add Android `RnxExtendedInitProvider` auto-init, 16 KB page size, and Gradle fixes
  - **Verification criteria**: `pnpm test:ffi` passes with `-Wall -Wextra -Werror`.
- [x] `P0.4`: Update TS native discovery (`__turboModuleProxy`), `NativeExtensionRuntime` staging/callbacks, `createNativeRuntimeAdapter` (`appVersion`/`libraryVersion`, `stageFromBytes`, promotion/cleanup), `HostCallContext`, and `onBeforeCommit`
  - **Verification criteria**: TypeScript compiles cleanly with no type errors.
- [x] `P0.5`: Replace `export * as`, convert relative `.ts` imports to `.js`, emit dual ESM/CJS, add `wasm/package.json`, and convert `react-native.config.js` to CommonJS
  - **Verification criteria**: `pnpm build && pnpm typecheck && pnpm test && pnpm test:web` pass.
- [x] `P0.6`: Add tests covering TurboModule discovery, native staging, `HostCallContext`, `onBeforeCommit`, and CJS loading
  - **Verification criteria**: `pnpm test && pnpm test:web` pass.
- [x] `P0.7`: Add Cargo release profile, 16 KB Android `RUSTFLAGS`, CI `build-android`/`build-ios` jobs in `release.yml`, and publish hygiene checks in `scripts/check-publish.mjs`
  - **Verification criteria**: `node scripts/build-android.mjs --dry-run && node scripts/build-ios.mjs --dry-run && pnpm pack:check` pass.
- [x] `P0.8`: Run full verification suite and close out Plan 0003 in `agent_docs/`
  - **Verification criteria**: All checks pass with 0 warnings/errors and `git status` is clean.
