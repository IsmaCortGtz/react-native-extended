# Plan 0004 — Streaming Native & OPFS Downloads

- **ID**: `0004`
- **Status**: `done`
- **Progress**: `7/7 steps`
- **Last updated**: `2026-12-29`
- **Related ADRs**: `ADR-006`, `ADR-007`, `ADR-008`, `ADR-009`, `ADR-010`
- **Open questions**: None

## Objective

Eliminate full-ZIP RAM buffering during extension downloads and installation across iOS, Android, and Web while keeping **zero HTTP/TLS dependencies in Rust** (`crates/rnx-core` and `crates/rnx-ffi`).

- **iOS**: `NSURLSession` (`NSURLSessionDataDelegate`) streams chunks directly to a temp file on disk, then hands the `file://` path to `rnx-ffi` (`storageInstallFromFile`).
- **Android**: `java.net.HttpURLConnection` (via lightweight JNI bridge) streams with a 64 KB buffer directly to a temp file on disk, then hands the `file://` path to `rnx-ffi`.
- **Web**: `fetch()` + `ReadableStream` inside the Web Worker streams chunks directly into OPFS (`FileSystemSyncAccessHandle`), then `rnx-wasm` validates the ZIP directly via a `Read + Seek` JS callback without loading the full archive into JS or WASM linear memory.

## Steps

- [x] `S1`: Create plan `0004-streaming-native-and-opfs-downloads.md` and update project memory (`plans/README.md`, `memory/state.md`).
  - **Verification criteria**: Plan and memory files updated in English per ADR-009.
- [x] `S2`: Add `RnxNativeDownloader.h` pluggable interface, wire `downloadToFile` and `removeTempFile` through `RnxExtendedBridge`, `RnxExtendedTurboModule`, and `NativeRnxExtended.ts`, and add C++ bridge unit tests.
  - **Verification criteria**: C++ bridge tests pass with mock platform downloader covering progress events, `maxBytes`, `abortOperation`, and cleanup.
- [x] `S3`: Implement iOS streaming downloader (`packages/react-native-extended/ios/RnxIosDownloader.mm`) using `NSURLSession` and register it in `RnxExtendedModuleProvider.mm`.
  - **Verification criteria**: `RnxIosDownloader.mm` writes chunks directly to disk with `maxBytes` and abort checks, registered on module init, included in podspec if present.
- [x] `S4`: Implement Android streaming downloader (`RnxAndroidDownloader.java` + `RnxAndroidDownloaderJni.cpp`) using `HttpURLConnection` and wire into `android/src/main/jni/CMakeLists.txt`.
  - **Verification criteria**: Java streams 64 KB chunks to disk, checks `maxBytes` and abort via JNI callback, and `JNI_OnLoad` registers the downloader with `rnx::setPlatformDownloader`.
- [x] `S5`: Add `validateExtensionZipFromReader` in `crates/rnx-wasm` and Worker-side OPFS streaming download in `packages/react-native-extended/src/web/worker/` and `src/web/runtime.ts`.
  - **Verification criteria**: `crates/rnx-wasm` compiles cleanly for `wasm32-unknown-unknown`; Web Worker streams `fetch()` chunks into OPFS and validates without full-RAM buffering, with fallback when OPFS is unavailable.
- [x] `S6`: Wire `ExtensionManager` (`installFromUrl`, `installFromRepository`) and `RepositoryClient` to use native streaming download on mobile, OPFS streaming on Web, and keep `fetchImpl` fallback.
  - **Verification criteria**: Progress callback and `AbortSignal` work across paths; temp files are always cleaned up in `finally`.
- [x] `S7`: Add unit/integration tests, run full verification gates (`cargo fmt --all`, `cargo clippy`, `cargo test --workspace`, `pnpm format`, `pnpm check`), and update `state.md` / `worklog.md`.
  - **Verification criteria**: All checks pass and handoff docs are updated.
