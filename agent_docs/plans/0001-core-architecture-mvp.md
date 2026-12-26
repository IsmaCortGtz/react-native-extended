# Plan 0001 — Core Architecture & MVP

- **ID**: `0001`
- **Status**: `in_progress`
- **Progress**: `24/28 steps`
- **Last updated**: `2026-12-26`
- **Related ADRs**: `ADR-001` through `ADR-010`
- **Open questions**: None

## Objective

Build the cross-platform `react-native-extended` library (iOS, Android with New Architecture, and `react-native-web`) featuring secure streaming ZIP/manifest validation (same Rust core on mobile and Web), optional Ed25519 signing (4 policies), 100% isolated WASM execution (`wasmi` on mobile; native WASM + JSPI with resumable `wasmi` fallback on Web without `SharedArrayBuffer`), linear-memory ABI supporting `raw`/`msgpack`/`json`, lifecycle management, repository protocol, configurable profiles, and a CLI.

> **Legend**: `[ ]` `pending` · `[~]` `in_progress` · `[x]` `done` · `[!]` `blocked` · `[-]` `skipped`
> Each step is sized to fit 1-3 short atomic commits (*Conventional Commits*, in English).

---

## Phase 0 — Specification and Monorepo Scaffolding (`3/3`)

- [x] `P0.1`: Formal specification for `manifest.json` (JSON Schema), `repository.json`, ABI (`rnx_alloc`/`rnx_dealloc` + `raw`/`msgpack`/`json` codecs), and typed error catalog.
  - **Verification criteria**: JSON Schemas and contract doc reviewed and consistent with `ADR-004`, `ADR-005`, and `ADR-008`.
- [x] `P0.2`: Initialize Cargo workspace (`crates/rnx-core`, `crates/rnx-ffi`, `crates/rnx-wasm`) and pnpm workspace (`packages/react-native-extended`, `packages/cli`) with `.gitignore`, `rustfmt.toml`, `oxlint`, `oxfmt`, TypeScript, and base scripts.
  - **Verification criteria**: `cargo check --workspace` and `pnpm -r --if-present typecheck` pass cleanly.
- [x] `P0.3`: Set up shared test utilities (ZIP fixture generator and minimal Rust-compilable `.wasm` fixture).
  - **Verification criteria**: Generator and fixture produce reproducible artifacts consumable from `cargo test`.

## Phase 1 — Rust Core: ZIP Validator, Security, and Manifest (`crates/rnx-core`) (`6/6`)

- [x] `P1.1`: Data models (`Manifest`, `AssetEntry`, `FunctionEntry`, `ValidationLimits`, `SignaturePolicy`, `RnxError`) and strict SemVer validation (`requiredLibraryVersion`, `requiredAppVersion`).
  - **Verification criteria**: Unit tests cover valid/incompatible SemVer ranges and missing/invalid fields.
- [x] `P1.2`: Secure streaming ZIP reader/extractor (real decompressed byte counting, per-file/total/entries/ratio/manifest/path limits, anti-Zip-Slip, anti-symlinks, anti-duplicates, header discrepancy checks, and allowed compression methods).
  - **Verification criteria**: Unit tests reject every attack vector live without trusting spoofed headers.
- [x] `P1.3`: Streaming SHA-256 verification + exact manifest check (0 orphans, 0 missing) + atomic extraction to a temp directory with cleanup on failure.
  - **Verification criteria**: Tests verify tampered hashes, extra files, and missing files fail cleanly without leaving residue on disk.
- [x] `P1.4`: Host callback system (`onManifest`, `onEntry`, `onProgress`, `onSuspicious`) with immediate cancellation signal (`abort`).
  - **Verification criteria**: Test confirms immediate abort from a callback and full temp-file cleanup.
- [x] `P1.5`: Ed25519 cryptographic verification of `manifest.json` (`manifest.sig`) across all 4 policies (`none`, `optional`, `pinned`, `tofu`).
  - **Verification criteria**: Tests cover all 4 policies, including rejecting a public key change on a `tofu` upgrade.
- [x] `P1.6`: Exhaustive adversarial test suite in Rust (zip bomb, spoofed header, zip slip, duplicate entry, orphan, missing file, corrupted hash, invalid signature, abort mid-stream).
  - **Verification criteria**: `cargo test -p rnx-core` and `cargo clippy -p rnx-core --all-targets` pass with no errors or warnings.

## Phase 2 — Rust WASM Runtime (`wasmi`) (`crates/rnx-core`) (`6/6`)

- [x] `P2.1`: Immutable `wasmi::Module` compiler/cache + fully isolated `Store`/`Instance` creation per invocation.
  - **Verification criteria**: Tests confirm state mutations in one invocation never leak into the next.
- [x] `P2.2`: Resource and security controls (`StoreLimits` for memory/tables, fuel metering, timeout/epoch interruption, `maxPayloadBytes`).
  - **Verification criteria**: Tests confirm clean termination of infinite loops, excessive `memory.grow`, and oversized payloads.
- [x] `P2.3`: Linear-memory ABI (`rnx_alloc`/`rnx_dealloc`) and `raw`, `msgpack`, and `json` codecs (optimizing high-volume binary transfers).
  - **Verification criteria**: Round-trip tests across all 3 codecs, including a large `raw` binary buffer without intermediate serialization.
- [x] `P2.4`: Permission engine (static per-extension/per-function declarations + dynamic `onPermissionCheck` hook) and host function registry.
  - **Verification criteria**: Tests confirm unauthorized functions never receive the import and `onPermissionCheck` blocks dynamically.
- [x] `P2.5`: Resumable host function execution (`wasmi` resumable calls) for non-blocking async bridging (native background thread and Web fallback).
  - **Verification criteria**: Test runs a WASM function performing multiple chained async host calls and returning the expected result.
- [x] `P2.6`: Integration test suite with real `.wasm` modules (infinite loop, OOM `memory.grow`, cross-function isolation, denied permissions, large `raw` binary transfer, async host calls).
  - **Verification criteria**: Full `cargo test -p rnx-core` suite passes.

## Phase 3 — Web Core (`crates/rnx-wasm`) and `react-native-web` Adapter (`5/5`)

- [x] `P3.1`: Compile `rnx-core` to WASM in `crates/rnx-wasm` (`wasm-bindgen`), exposing the ZIP/Manifest/SHA-256/Ed25519 validator and resumable `wasmi` runtime (fallback).
  - **Verification criteria**: Clean `wasm32-unknown-unknown` build with JS-side validation and execution smoke tests passing.
- [x] `P3.2`: Implement Web `StorageBackend`: **OPFS** for files/assets (atomic extraction and `Blob` URLs with `revokeObjectURL` cleanup) + **IndexedDB** for ACID registry transactions.
  - **Verification criteria**: Tests cover install, asset reads, atomic upgrade, and cleanup on error/uninstall.
- [x] `P3.3`: Implement isolated Web Worker pool + `postMessage(callId)` RPC protocol with `Transferable` buffers, module memory-limit inspection, and `worker.terminate()` timeouts.
  - **Verification criteria**: Tests confirm zero-copy `ArrayBuffer` transfers, `callId` correlation, and clean termination on timeout.
- [x] `P3.4`: Integrate native WASM execution with **JSPI** (`WebAssembly.Suspending`) and transparent detection/fallback to resumable `wasmi` on browsers without JSPI (keeping pure functions on native WASM).
  - **Verification criteria**: Tests pass on both JSPI and resumable `wasmi` fallback paths without `SharedArrayBuffer`.
- [x] `P3.5`: Automated real-browser test suite (including the same malicious ZIP corpus, OPFS+IDB, and async host calls without `SharedArrayBuffer`).
  - **Verification criteria**: Full Web test suite passes.

## Phase 4 — React Native New Architecture Native Integration (iOS and Android) (`4/4`)

- [x] `P4.1`: FFI layer (`crates/rnx-ffi`) with safe C API for streaming validation from `file://` paths, progress/abort callbacks, and WASM execution on Rust background threads.
  - **Verification criteria**: Rust/C FFI tests confirm memory safety, streaming, and cancellation.
- [x] `P4.2`: Native **CxxTurboModule / JSI** module in `packages/react-native-extended` bridging JS <-> C++ <-> `rnx-ffi` without blocking the JS thread during async host calls.
  - **Verification criteria**: Clean native module build and verified bidirectional JS <-> Rust calls.
- [x] `P4.3`: OS private sandbox storage on iOS and Android, atomic installation, `verifyOnLoad`, and asset exposure (`file://` URIs and binary reads).
  - **Verification criteria**: Clean install, asset reading, load-time verification, and uninstall.
- [x] `P4.4`: Cross-compilation and native packaging scripts (Gradle/Android `.so` ABIs and Podspec/iOS `.xcframework`) plus a minimal example app for device/emulator verification.
  - **Verification criteria**: Reproducible scripts ready for local/CI builds and example app configured.

## Phase 5 — Lifecycle, Repository Protocol, Profiles, and DX (`0/4`)

- [ ] `P5.1`: `ExtensionManager` and `ExtensionRegistry` (tracking by `id`, duplicates, atomic upgrades with rollback, anti-downgrade protection, new-permission alerts on upgrade, `enable`/`disable`/`uninstall`).
  - **Verification criteria**: Tests cover duplicate install, upgrade rollback, downgrade rejection, and permission diffs.
- [ ] `P5.2`: `RepositoryClient` (URL templates `{{app}}`, `{{library}}`, `{{platform}}`, `{{appId}}`, custom; streaming download with pre-flight limits; `list()`, `search()`, `checkUpdates()`, `installFromRepository()`, multi-repository).
  - **Verification criteria**: Mock-server tests verify variable expansion, filtering, update detection, and download limits.
- [ ] `P5.3`: Configuration profiles/presets (`balanced`, `assetHeavy`, `dataIntensive`, `computeHeavy`, `strict`) with global, per-extension, and per-call overrides plus ergonomic typed public TS API.
  - **Verification criteria**: `pnpm typecheck`, `pnpm lint`, and profile resolution/merging unit tests pass.
- [ ] `P5.4`: CLI (`packages/cli`: `init`, `pack`, `sign`, `verify`) + extension templates (Rust and AssemblyScript) + CI workflows (Rust tests, Web tests, Android and iOS builds).
  - **Verification criteria**: End-to-end `init -> pack -> sign -> verify` flow produces a valid `.zip` installable by core tests.
