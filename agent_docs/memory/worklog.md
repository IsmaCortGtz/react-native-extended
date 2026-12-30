# Worklog

Concise chronological log of sessions and handoffs across agents/models. Add new entries at the top (newest first).

---

## 2026-12-29 — Completed Plan 0004 (streaming native & OPFS downloads, zero HTTP/TLS in Rust)
- **Summary**:
  - Added pluggable C++ downloader interface (`cpp/RnxNativeDownloader.h`) and wired `hasNativeDownloader`, `downloadToFile`, and `removeTempFile` through `RnxExtendedBridge.{h,cpp}`, `RnxExtendedTurboModule.cpp`, `src/native/NativeRnxExtended.ts`, and `src/native/runtime.ts`, with unit tests in `cpp/tests/bridge_test.cpp`.
  - Implemented iOS streaming downloader (`ios/RnxIosDownloader.{h,mm}`) using `NSURLSessionDataDelegate` writing chunks straight to disk and registered it in `ios/RnxExtendedModuleProvider.mm`.
  - Implemented Android streaming downloader (`android/src/main/java/com/rnxextended/RnxAndroidDownloader.java` + `android/src/main/jni/RnxAndroidDownloaderJni.cpp`) using `HttpURLConnection` (64 KB buffer) and wired it into `android/src/main/jni/CMakeLists.txt`.
  - Added `validate_zip_reader` in `crates/rnx-wasm/src/bridge.rs` and `validateExtensionZipFromReader` (`Read + Seek` over JS `readAt` callback) in `crates/rnx-wasm/src/lib.rs`, plus Worker-side OPFS streaming download in `src/web/worker/opfsDownload.ts`, `protocol.ts`, and `executor.ts`.
  - Added `resolveExtensionRelease` in `src/repository.ts`, wired native streaming hooks in `src/adapters.ts`, and added `installFromUrl` + updated `installFromRepository` in `src/manager.ts` with `fetchImpl` fallback and `finally` temp cleanup.
- **Verification**: `cargo check -p rnx-wasm --target wasm32-unknown-unknown`, `pnpm format`, `pnpm check`, `pnpm test`, and `pnpm test:ffi` (`c_ffi_host PASS`, `bridge_test PASS`) all passed with 0 errors and 0 warnings.
- **Next step**: Rebuild the Web WASM bundle (`pnpm wasm:build`) if shipping updated JS bindings, and verify end-to-end on real iOS/Android devices.

## 2026-12-27 — Prepared patch `v0.2.3` (Bridgeless TurboModule fallbacks & TOFU `null` continuity)
- **Summary**:
  - Confirmed item 1 (eager `web` barrel re-export removed from root entrypoint) was already resolved in local `v0.2.2` (`f11d129`, `349cb27`).
  - Added guarded `globalThis.nativeModuleProxy?.RnxExtended` fallback and `setReactNativeModuleFallback(...)` in `src/native/NativeRnxExtended.ts`, keeping it free of `react-native` Flow imports so Web/Node bundlers (`esbuild`, Vite, Webpack) never fail.
  - Added React Native–only `src/native/rnLookup.ts` plus `src/index.rn.ts` / `src/native/index.rn.ts` wired via `package.json` `"react-native"` field, `"exports"` `"react-native"` conditions, and `"sideEffects"` so Metro resolves `TurboModuleRegistry.get("RnxExtended")` and `NativeModules.RnxExtended` automatically on RN 0.89+ Bridgeless.
  - Fixed `resolveTofuPolicy` in `src/registry.ts` to treat both `undefined` and `null` `pinnedFingerprint` as "inherit `existing?.tofuFingerprint ?? null`", preserving `SIGNATURE_KEY_MISMATCH` (`1205`) and `SIGNATURE_MISSING` (`1201`) enforcement on upgrades.
  - Added unit/regression tests and publish checks for the RN entrypoints, `nativeModuleProxy`, `rnLookup`, and TOFU `null` continuity; bumped workspace crates and npm packages to `0.2.3` and rebuilt `rnx-wasm`.
- **Next step**: Tag and push `v0.2.3` (`git tag -a v0.2.3 -m "Release v0.2.3" && git push origin main --follow-tags`) to trigger `.github/workflows/release.yml`.

## 2026-12-27 — Prepared patch `v0.2.2` (remove `web` barrel re-export for Metro compatibility)
- **Summary**:
  - Removed `import * as web from "./web/index.js"` / `web` re-export from `packages/react-native-extended/src/index.ts` so Metro on iOS/Android never traverses `web/runtime.js` dynamic `import(/* @vite-ignore */ jsUrl)`.
  - Updated `README.md`, `docs/guide/getting-started.md`, `docs/guide/setup-web.md`, and `docs/reference/api.md` to import `WebExtensionRuntime` from `"react-native-extended/web"`.
  - Added Metro-compatibility graph test (ESM + CJS) and subpath assertions in `packages/react-native-extended/test/native/native-runtime.test.mjs`, plus `./web/` / `web` hygiene checks in `scripts/check-publish.mjs`.
  - Bumped workspace crates and npm packages to `0.2.2` and rebuilt `rnx-wasm` to keep `coreVersion()` in sync.
- **Next step**: Tag and push `v0.2.2` (`git tag -a v0.2.2 -m "Release v0.2.2" && git push origin main --follow-tags`) to trigger `.github/workflows/release.yml`.

## 2026-12-27 — Prepared patch `v0.2.1` (RN 0.89+ C++20, autolinking & duplicate Android build fixes)
- **Summary**:
  - Upgraded native C++ standard from C++17 to C++20 across `android/src/main/jni/CMakeLists.txt` (with `cxx_std_20`), `react-native-extended.podspec`, and `scripts/test-ffi.mjs`.
  - Removed `codegenConfig` from `packages/react-native-extended/package.json` (which failed `@react-native/codegen` on `ArrayBuffer` and referenced an ungenerated `RnxExtendedSpec.h`), set `dependency.platforms.android.libraryName: "RnxExtendedSpec"` in `react-native.config.js`, and added Android-guarded stub `cpp/RnxExtendedSpec.h` with `RnxExtendedSpec_ModuleProvider`.
  - Added `namespace facebook::react { using RnxExtendedTurboModule = ::rnx::RnxExtendedTurboModule; }` alias to `cpp/RnxExtendedTurboModule.h` and guarded iOS `+load` auto-registration (`registerCxxModuleToGlobalModuleMap`) in `ios/RnxExtendedModuleProvider.mm`.
  - Removed duplicate `externalNativeBuild` blocks and `sourceSets.main.jniLibs` from `android/build.gradle` so `:app` compiles and packages `librnx_extended_cxxmodule.so` once.
  - Added native packaging/autolinking regression test and `package/cpp/RnxExtendedSpec.h` publish check, then bumped workspace crates and npm packages to `0.2.1`.
- **Next step**: Push `main` and annotated tag `v0.2.1` to trigger `.github/workflows/release.yml` when ready.

## 2026-12-27 — Bumped version to `v0.2.0` and triggered release deploy
- **Summary**: Bumped workspace crates (`Cargo.toml`, `rnx-ffi`, `rnx-wasm`) and npm packages (`react-native-extended`, `@react-native-extended/cli`) to `0.2.0`, updated `LIBRARY_VERSION`, `CLI_VERSION`, `README.md` badge, and default fixture `requiredLibraryVersion` in `rnx-test-utils` (`^0.1.0` -> `>=0.1.0`). Pushed `main` and annotated tag `v0.2.0` to trigger `.github/workflows/release.yml` (including Android 16 KB page size & iOS `RnxFfi.xcframework` prebuilt binaries, `--require-native` publish check, and OIDC Trusted Publishing).

## 2026-12-27 — Completed Plan 0003 (native readiness, prebuilt binaries pipeline, safety, dual ESM/CJS)
- **Summary**:
  - `0003/P0.1` (`c72c27c`): registered Plan 0003 in `agent_docs/`.
  - `0003/P0.2` (`5800d7e`): added `validate_and_extract_bytes_sync` / `rnx_validate_and_extract_bytes_async`, `commit_staged` / `rnx_storage_commit_staged`, and `cleanup_staged` / `rnx_storage_cleanup_staged` with staging path guards in `crates/rnx-ffi`, synced both `rnx_ffi.h` headers, and added unit tests.
  - `0003/P0.3` (`945bb12`): wired new staging methods into `RnxExtendedBridge` and `bridge_test.cpp`; refactored `RnxExtendedTurboModule` to use `std::shared_ptr<RnxExtendedBridge>` and `std::shared_ptr<DispatchersState>`/`std::weak_ptr` (removing all `[&mod]` worker captures and unused `makePromise`) plus dynamic `resolvedSandboxRoot()`; updated `codegen/NativeRnxExtended.ts`; added Android `RnxExtendedInitProvider` auto-init registered in `AndroidManifest.xml`; added 16 KB page size linker flag in `CMakeLists.txt`; parameterized CMake version and removed hardcoded `fbjni:0.6.0` in `android/build.gradle`.
  - `0003/P0.4` (`b76baed`): added `HostCallContext`, updated `getNativeRnxModule()` to probe `globalThis.__turboModuleProxy` first with `TurboModuleRegistry.get` fallback, exposed `readonly appVersion`/`libraryVersion` and callback-wired staging helpers on `NativeExtensionRuntime`, fixed all 4 bugs in `createNativeRuntimeAdapter`, passed `HostCallContext` on native and Web, and added async `onBeforeCommit` in `ExtensionManager`.
  - `0003/P0.5` (`0dacf0a`): replaced `export * as native/web`, converted relative `.ts` imports to `.js` across 28 files, configured dual ESM (`dist/esm`) + CJS (`dist/cjs`) build with clean `.d.ts` files, added `wasm/package.json` marker via `scripts/build-wasm.mjs`, converted `react-native.config.js` to CommonJS, and updated test imports.
  - `0003/P0.6` (`2d7d5a3`): added tests for `getNativeRnxModule()`, `HostCallContext` (native & Web), `createNativeRuntimeAdapter` + `ExtensionManager` staging/promotion/cleanup/bytes, `onBeforeCommit`, and CJS `require()`.
  - `0003/P0.7` (`7b6b474`): added `[profile.release]` (`opt-level = "z"`, `lto = true`, `codegen-units = 1`, `strip = "symbols"`) in `Cargo.toml`, 16 KB page size `RUSTFLAGS` in `scripts/build-android.mjs`, `build-android` & `build-ios` CI jobs + `--require-native` in `.github/workflows/release.yml`, and dual-package/hygiene assertions in `scripts/check-publish.mjs`.
  - Polish (`7f724df`, plus warning cleanup commit): applied `oxfmt`, passed `--config profile.release.strip="none"` to `rnx-wasm` in `scripts/build-wasm.mjs` (eliminating `wasm-bindgen` warning while keeping native `strip = "symbols"`), and allowed `__turboModuleProxy` in `.oxlintrc.json`.
- **Verification**: full suite passed (`pnpm format`, `pnpm rust:fmt`, `pnpm wasm:build`, `pnpm check` with 0 `oxlint` warnings and 0 `clippy` warnings, `pnpm test`, `pnpm test:ffi`, `pnpm wasm:smoke`, `pnpm test:web`, `pnpm pack:check`).
- **Next step**: Bump version in a separate release commit and push tag to trigger the new prebuilt binary release pipeline, then verify end-to-end on CartoRidge.

## 2026-12-27 — Bumped version to `v0.1.1` for OIDC Trusted Publishing release
- **Summary**: Since `0.1.0` was already manually bootstrapped on both npm and crates.io, bumped workspace crates (`Cargo.toml`, `rnx-ffi`, `rnx-wasm`) and npm packages (`react-native-extended`, `@react-native-extended/cli`) to `0.1.1`, updated `LIBRARY_VERSION` / `CLI_VERSION` / `README.md` badge, and made `scripts/smoke-wasm.mjs` read the expected version dynamically from `packages/react-native-extended/package.json`. Pushed `main` and annotated tag `v0.1.1` to trigger `.github/workflows/release.yml` via OIDC Trusted Publishing.

## 2026-12-27 — Switched release workflow to OIDC Trusted Publishing
- **Summary**: Updated `.github/workflows/release.yml` to use OIDC Trusted Publishing with zero long-lived secrets for both **npm** (`publish-npm`: `environment: release`, `id-token: write`, no `registry-url`/`NODE_AUTH_TOKEN`, `npm install -g npm@latest`, `pnpm pack` rewriting `workspace:^`, `npm publish --access public --provenance`) and **crates.io** (`publish-crates`: `environment: release`, `id-token: write`, `rust-lang/crates-io-auth-action@v1` issuing a short-lived token). Updated `README.md` publishing notes and `agent_docs/memory/state.md`.
- **Next step**: Enable GitHub Pages (GitHub Actions source), create the `release` environment on GitHub, bootstrap first releases once, and link Trusted Publishers on npmjs.com and crates.io.

## 2026-12-26 — Completed Plan 0002 (VitePress docs, GitHub Pages, README, publishing prep)
- **Summary**:
  - `0002/P1` (`eb444d5`): configured npm build outputs (`tsconfig.build.json` with `rewriteRelativeImportExtensions`, bundled `wasm/` sync in `scripts/build-wasm.mjs`, package exports/metadata/README/LICENSE for `react-native-extended` and `@react-native-extended/cli`), replaced relative `semver.ts` import in CLI with `react-native-extended` (`workspace:^`), updated `Cargo.toml` metadata across `rnx-core`/`rnx-ffi`/`rnx-wasm`, fixed podspec URLs, and added `scripts/check-publish.mjs` + `.github/workflows/release.yml`.
  - `0002/P2` (`98533ba`): installed `vitepress ^1.6.4`, copied `assets/icon.svg` to `docs/public/icon.svg`, added `docs/.vitepress/config.mts` (`base: "/react-native-extended/"`, local search, clean URLs), added `docs:*` scripts, and created `.github/workflows/docs.yml` for GitHub Pages deployment.
  - `0002/P3` (`079453f`): authored 14 English docs pages focused on React Native app integration (`docs/index.md`, `docs/guide/*`, `docs/reference/*`) and added a markdown-it `code_inline` `v-pre` hook in `config.mts` so `{{...}}` placeholders render safely in VitePress without mutating `docs/spec/README.md`.
  - `0002/P4` (`a4271d9`): refreshed root `README.md` with VitePress docs links, accurate shipped API snippets, CLI section, publishing table, and updated commands.
- **Verification**: full end-to-end check suite (`pnpm format && pnpm rust:fmt && pnpm check && pnpm test && pnpm test:ffi && pnpm docs:build && pnpm pack:check && pnpm wasm:smoke && pnpm test:web`) passed with 0 errors and 0 warnings.
- **Next step**: Enable GitHub Pages (GitHub Actions source), push `main`, configure `NPM_TOKEN` / `CARGO_REGISTRY_TOKEN`, and release `v0.1.0`.

## 2026-12-26 — Completed Phase 5 and Plan 0001 (lifecycle, repositories, presets, CLI, CI)
- **Summary**:
  - `0001/P5.1` (`6615b6b`): added `semver.ts`, `registry.ts` (`ExtensionRegistry`, permission diffing, anti-downgrade, TOFU pinning continuity), `manager.ts` (`ExtensionManager` two-phase stage/commit/rollback lifecycle), `adapters.ts` (`createWebRuntimeAdapter`, `createNativeRuntimeAdapter`), `WebExtensionRuntime.validateBytes`, and `test/core/manager.test.mjs`.
  - `0001/P5.2` (`481f852`): added `sha256.ts` (Web Crypto + pure-TS FIPS 180-4 fallback), `repository.ts` (`RepositoryClient`, `expandUrlTemplate`, strict `repository.schema.json` validation, streaming download size/SHA-256 checks, multi-repo `list`/`search`/`checkUpdates`), wired repository methods onto `ExtensionManager`, and added mock HTTP server tests in `test/core/repository.test.mjs`.
  - `0001/P5.3` (`090da3f`): added `presets.ts` matching `docs/spec/presets.md` byte-for-byte with 4-level override precedence (`preset < global < per-extension < per-call`) and strict `CONFIG_INVALID` invariants; exposed unified public TS API from `packages/react-native-extended/src/index.ts`; added `test/core/presets.test.mjs`.
  - `0001/P5.4` (`1046acd`): installed `@types/node` in `packages/cli` (added `"types": ["node"]` in `tsconfig.json`), implemented `rnx` CLI (`bin/rnx.mjs`, `src/{zip,crypto,templates,commands,cli,index}.ts`) supporting `init`, `keygen`, `pack`, `sign`, `verify` with Rust and AssemblyScript templates, verified full interop against real `rnx-wasm` (`rnx-core`) validator & `ResumableWasmRuntime` in `packages/cli/test/cli.test.mjs`, and added `.github/workflows/ci.yml` (Rust/TS, Web browser, Android, and iOS jobs).
- **Verification**: `pnpm format && pnpm rust:fmt && pnpm check && pnpm test && pnpm test:ffi && pnpm wasm:smoke && pnpm test:web` passed with 0 warnings and 0 errors (`rnx-core` 30+8+8, `rnx-ffi` 6, `rnx-wasm` 3, `rnx-test-utils` 6, `react-native-extended` `test:core` 8/8 + `test:native` 1/1, `cli` 1/1 with `rnx-wasm` interop, `c_ffi_host PASS`, `bridge_test PASS`, Chrome Web suite 6/6).
- **Next step**: Plan `0001` complete (`28/28`). Optional next steps: device/emulator QA with `examples/rn-app/` and release prep.

## 2026-12-26 — Completed Phase 4 (rnx-ffi, CxxTurboModule/JSI, native sandbox, packaging)
- **Summary**:
  - `0001/P4.1` (`34293ac`): built safe C ABI in `crates/rnx-ffi` (`include/rnx_ffi.h`, `types.rs`, `validate.rs`, `runtime.rs`, `ffi.rs`) with `#[unsafe(no_mangle)]`, unwind guards, `unsafe` strictly scoped to `ffi.rs`, `file://` URI streaming validation, cooperative abort, SHA-256 verification, and background-thread resumable `wasmi` execution; verified via Rust tests and strict C11 host test `crates/rnx-ffi/tests/c_ffi_host.c`.
  - `0001/P4.2` (`b727011`): added `RnxExtendedBridge.{h,cpp}` (pure C++17 RAII wrapper), `RnxExtendedTurboModule.{h,cpp}` (RN New Arch >= 0.76 CxxTurboModule/JSI adapter), `codegen/NativeRnxExtended.ts`, synced `cpp/include/rnx_ffi.h`, and `cpp/tests/bridge_test.cpp` using a single-threaded `MockCallInvoker` event loop.
  - `0001/P4.3` (`5c3d796`): added `crates/rnx-ffi/src/storage.rs` (OS private sandbox layout, atomic `registry.json` writes, immutable slots, `verifyOnLoad` enforced before warm-cache reuse, `file://` asset URIs, uninstall + cache eviction), derived `Deserialize` on `SignatureVerification` in `rnx-core`, extracted shared `src/codec.ts`, added TS `NativeStorageBackend` / `NativeExtensionRuntime`, and added `test/native/native-runtime.test.mjs`.
  - `0001/P4.4` (`9e19766`): added Android Gradle/CMake/Java package (`android/`), iOS Podspec/ObjC++ provider (`react-native-extended.podspec`, `ios/`), `react-native.config.js`, `codegenConfig`, `scripts/{build-android.mjs,build-ios.mjs,test-ffi.mjs}`, root npm scripts (`test:ffi`, `test:native`, `build:android`, `build:ios`), and minimal RN >= 0.76 example app under `examples/rn-app/`.
- **Verification**: `pnpm format && pnpm rust:fmt && pnpm check && pnpm test:ffi && pnpm test:native && node scripts/build-android.mjs --dry-run && node scripts/build-ios.mjs --dry-run && pnpm wasm:smoke && pnpm test:web` passed (after fixing 1 `unicorn(no-array-sort)` warning in `scripts/build-android.mjs`, re-verified with `pnpm lint` -> 0 warnings, 0 errors; `rnx-core` 30+8+8, `rnx-ffi` 6, `rnx-wasm` 3, `rnx-test-utils` 6, `c_ffi_host PASS`, `bridge_test PASS`, `test:native` 1/1, Chrome Web suite 6/6).
- **Next step**: Start `0001/P5.1` (`ExtensionManager` and `ExtensionRegistry`).

## 2026-12-26 — Completed Phase 3 (crates/rnx-wasm and react-native-web adapter)
- **Summary**:
  - `0001/P3.1` (`2e4043a`): installed `wasm32-unknown-unknown` and `wasm-bindgen-cli 0.2.131`; built `crates/rnx-wasm` (`bridge.rs`, `lib.rs`, `getrandom/js` on `wasm32`) exposing `validateExtensionZip`, `inspectWasmModule`, and `ResumableWasmRuntime`/`ResumableStepHandle`; added `scripts/build-wasm.mjs`, `scripts/smoke-wasm.mjs`, and `rnx-test-utils` `export_corpus` example.
  - `0001/P3.2` (`737ad2e`): added shared `src/types.ts` and `WebStorageBackend` (`RnxIndexedDbRegistry`, `OpfsFileStore`, `BlobUrlRegistry`) with immutable slot writes, ACID commits, and automatic Blob URL revocation; enabled `allowImportingTsExtensions` in `tsconfig.base.json`.
  - `0001/P3.3` (`ef18d33`): added Web `abi.ts`, pure-TS binary `wasmInspect.ts` (enforcing explicit `max` memory on Web), `worker/protocol.ts`, and `WebWorkerPool` (zero-copy `Transferable` `ArrayBuffer` RPC, dynamic `onPermissionCheck`, `maxHostCalls`, `worker.terminate()` timeouts with clean recreation).
  - `0001/P3.4` (`7e47301`): added `worker/jspi.ts`, `worker/executor.ts`, `worker/entry.ts`, and `WebExtensionRuntime` supporting native WASM for pure functions, native WASM + JSPI (`WebAssembly.Suspending`/`promising`) for async host calls, and lazily loaded resumable `wasmi` fallback (`rnx-wasm`).
  - `0001/P3.5` (`2a82a42`): added `playwright-core`, `esbuild`, `@msgpack/msgpack`, and `pnpm test:web` executing 6 suites inside real headless Google Chrome 159 with no `COOP`/`COEP` headers (`crossOriginIsolated === false`).
- **Verification**: `pnpm format && pnpm rust:fmt && pnpm check && pnpm wasm:smoke && pnpm test:web` passed with 0 errors and 0 warnings (`rnx-core`: 30 + 8 + 8, `rnx-wasm`: 3, `rnx-test-utils`: 6, `rnx-ffi`: 1, Node smoke passed, 6/6 real-browser Chrome tests passed).
- **Next step**: Start `0001/P4.1` (C FFI layer in `crates/rnx-ffi`).

## 2026-12-26 — Completed Phase 2 (crates/rnx-core wasmi runtime)
- **Summary**:
  - `0001/P2.1` (`a6cc509`): added `wasmi 2.0.6` (no `memory64`) and `rmp-serde 1.3.1`; built `runtime/mod.rs` and `runtime/cache.rs` (`CompiledModule`, `ModuleCache`, `instantiate_isolated`) plus `stateful_counter_wasm` and `echo_wasm_with_max_pages` fixtures.
  - `0001/P2.2` (`1d8ad1a`): added `runtime/limits.rs` (`RnxResourceLimiter`, `validate_module_memory`, `wasm32`-safe `ExecutionDeadline`, `FuelBudget`, `check_payload_size`, `map_wasmi_error`) plus `infinite_loop_wasm` and `oom_memory_grow_wasm`.
  - `0001/P2.3` (`8e494f4`): added `runtime/abi.rs` implementing ABI v1 8-byte framing, direct linear-memory writes/reads, `raw`/`msgpack`/`json` codecs, guest error decoding, and `rnx_abi_version` check.
  - `0001/P2.4` (`256f1b2`): added `runtime/permissions.rs` (`HostFunctionRegistry`, static import authorization, dynamic `PermissionChecker`).
  - `0001/P2.5` (`0d3f6ff`): added `runtime/executor.rs` (`WasmRuntime`, `InvocationStep`, `SuspendedInvocation`) using `wasmi` `call_resumable` for chained non-blocking host calls without `SharedArrayBuffer`, plus `host_call_chain_wasm`, `trap_unreachable_wasm`, `guest_error_wasm`, and `bad_abi_version_wasm`.
  - `0001/P2.6` (`afa5ad6`): added `crates/rnx-core/tests/wasm_runtime.rs` covering state isolation, fuel/timeout/abort termination, OOM/memory limits, traps/guest errors/bad ABI, all 3 codecs + 2 MiB `raw` transfer, static/dynamic permissions, `max_host_calls`, background-thread chained async calls, and full Phase 1+2 pipeline.
- **Verification**: `pnpm format && pnpm rust:fmt && pnpm check && cargo test -p rnx-core && cargo clippy -p rnx-core --all-targets -- -D warnings` passed with 0 warnings and 0 errors (`rnx-core`: 30 unit + 8 adversarial + 8 WASM runtime tests).
- **Next step**: Install `wasm32-unknown-unknown` and start `0001/P3.1` (`crates/rnx-wasm`).

## 2026-12-26 — Completed Phase 1 (crates/rnx-core ZIP validator, security, manifest, Ed25519)
- **Summary**:
  - `0001/P1.1` (`b949d85`): added `error.rs`, `config.rs`, and `manifest.rs` with full typed error catalog (`1001`–`1699`), 5 presets, strict validation invariants, manifest schema/cross-field checks, anti-Zip-Slip path validator, and SemVer compatibility checks.
  - `0001/P1.2` (`fe833bb`): added `zip.rs` streaming PKZIP 2.0 reader (16 KiB buffer, EOCD/CD/LFH cross-validation, span overlap rejection, Unix symlink/special-file rejection, case-insensitive duplicates, encrypted/compression checks, live ratio/size/total enforcement).
  - `0001/P1.3` (`e1943b1`): added `extract.rs` (`ExtractionSink`, `MemorySink`, `TempDirSink` with `Drop` cleanup and atomic `commit_to`) and `validator.rs` (streaming SHA-256 verification and exact 0-orphan / 0-missing enforcement).
  - `0001/P1.4` (`ff0d30e`): added `callbacks.rs` (`AbortHandle`, `ValidationCallbacks`, heuristics) wired into `validator.rs` with chunk-level abort and full cleanup.
  - `0001/P1.5` (`c90ca4d`): added `signature.rs` with strict Ed25519 `manifest.sig` verification (`verify_strict`) across `none`, `optional`, `pinned`, and `tofu` policies, emitting `UnsignedPackage` warnings when unverified.
  - `0001/P1.6` (`495b85d`): added `crates/rnx-core/tests/adversarial_validation.rs` exercising valid packages, zip bombs, spoofed headers, overlapping spans, Zip Slip, symlinks, duplicates, limits, manifest/hash/SemVer/permission failures, all 4 Ed25519 policies, mid-stream abort, and wire JSON error serialization across both `MemorySink` and `TempDirSink`.
- **Verification**: `pnpm format && pnpm rust:fmt && pnpm check && cargo test -p rnx-core && cargo clippy -p rnx-core --all-targets -- -D warnings` passed with 0 warnings and 0 errors (`rnx-core`: 19 unit + 8 adversarial integration tests).
- **Next step**: Start `0001/P2.1` (immutable `wasmi::Module` compiler/cache and ephemeral `Store`/`Instance` isolation).

## 2026-12-26 — Completed Phase 0 (P0.1 formal specs and P0.3 test utilities)
- **Summary**:
  - Completed `0001/P0.1` (`c43cf98`): authored formal specs in `docs/spec/` (`manifest.schema.json`, `manifest-sig.schema.json`, `repository.schema.json`, `abi.md`, `errors.md`, `presets.md`, `README.md`) aligned with `ADR-001` through `ADR-008`.
  - Completed `0001/P0.3` (`b4d551b`): added workspace crate `crates/rnx-test-utils` (`zip_builder`, `signing`, `wasm`, `extension_builder`) with deterministic PKZIP 2.0, Ed25519 signing, and WAT ABI v1 fixtures; added standalone Rust-compilable `fixtures/wasm-echo`; wired `rnx-test-utils` into `crates/rnx-core` `[dev-dependencies]` with a reproducibility smoke test.
- **Verification**: JSON Schema Draft 2020-12 parse check, `pnpm format && pnpm check` (`oxfmt --check`, `oxlint`, `tsc --noEmit`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`), plus `cargo clippy` and `cargo test` on `fixtures/wasm-echo/Cargo.toml` — all passed with 0 warnings and 0 errors.
- **Next step**: Start `0001/P1.1` (data models and strict SemVer validation in `crates/rnx-core`).

## 2026-12-26 — Added MIT license, project icon, and README
- **Summary**:
  - Added root MIT `LICENSE` and `"license": "MIT"` metadata to workspace `package.json` files (`674968f`).
  - Created custom `assets/icon.svg` and polished `README.md` with badges, target API usage examples, presets/security tables, platform architecture, and development guide.
- **Verification**: `pnpm format && pnpm check` passed, all README relative links verified, English-only check clean.
- **Next step**: Start `0001/P0.1` (formal specification for `manifest.json`, `repository.json`, ABI, and typed error catalog).

## 2026-12-26 — Initial commit, CLI-only formatting rule (ADR-010), and P0.2 scaffolding
- **Summary**:
  - Created initial commit `b91c326` (`docs(agent): initialize AGENTS.md and agent_docs system`).
  - Added `ADR-010` enforcing CLI-only formatting/linting (`oxlint`, `oxfmt`, `rustfmt`, `clippy`) and updated `AGENTS.md` (`fc4b39f`).
  - Completed `0001/P0.2`: scaffolded Cargo workspace (`crates/rnx-core`, `crates/rnx-ffi`, `crates/rnx-wasm`, `rustfmt.toml`, `.gitignore`) and pnpm workspace (`packages/react-native-extended`, `packages/cli`, `tsconfig.base.json`, `.oxlintrc.json`, `.oxfmtrc.json`, root `pnpm check` script).
- **Verification**: `pnpm format && pnpm check` passed (`oxfmt --check`, `oxlint`, `tsc --noEmit`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`).
- **Next step**: Start `0001/P0.1` (formal specification for `manifest.json`, `repository.json`, ABI, and typed error catalog).

## 2026-12-26 — Initial environment setup, memory/plan system, and English-only policy
- **Summary**:
  - Inspected empty workspace `/home/ismael/Dev/react-native-extended` and verified local toolchain (Node `v24.21.0`, `pnpm 11.22.0`, `yarn 1.22.22`, Rust `1.93.0`, Git `2.39.5`).
  - Defined and confirmed cross-platform architecture (`ADR-001` through `ADR-008`).
  - Initialized Git repository on branch `main` (no commits yet).
  - Created lean `AGENTS.md` (progressive disclosure per HumanLayer guidelines) and `agent_docs/` system (architecture reference, Conventional Commits git workflow, memory/plan protocol, state snapshot, ADRs, questions log, and foundational plan `0001-core-architecture-mvp.md` with 6 phases and 28 steps).
  - Enforced English-only repository rule (`ADR-009`) and translated all repository files (`AGENTS.md` and `agent_docs/*`) into English.
- **Verification**: File tree check, `AGENTS.md` line count, cross-reference validation, exact step count check (`28`), Spanish-residue check, and `git status`.
- **Next step**: Confirm whether to make the initial commit and begin `0001/P0.1` (formal specification for `manifest.json`, `repository.json`, ABI, and typed errors).
