# Architecture — react-native-extended

Technical reference for the confirmed design. Describes target behavior and system invariants without duplicating source code (once code exists in the monorepo, prefer `path:line` pointers).

## 1. Platform Matrix

| Concern | iOS / Android (RN New Arch >= 0.76) | Web (`react-native-web`) |
| --- | --- | --- |
| Bridge / Host | **CxxTurboModule / JSI** linked to `crates/rnx-ffi` | TS adapter + Web Worker pool |
| WASM Runtime | **`wasmi`** (pure Rust interpreter, no JIT; iOS W^X compliant) | **Native WASM** in isolated Web Worker (fallback to resumable `wasmi` when JSPI is unavailable and async host calls are needed) |
| ZIP / Manifest Validator | Native `crates/rnx-core` (streaming from `file://` on disk) | `crates/rnx-wasm` (`rnx-core` compiled to WASM for exact security parity, including `validateExtensionZipFromReader` for OPFS) |
| Archive Downloads | OS-native streaming (`NSURLSession` on iOS, `HttpURLConnection` via JNI on Android) to temp file, zero HTTP/TLS in Rust | Worker-side `fetch()` + `ReadableStream` streaming into OPFS (`FileSystemSyncAccessHandle`) |
| File Storage | OS private sandbox filesystem | **OPFS** (Origin Private File System) with streaming read/write |
| Registry / Catalog | State managed in private storage | **IndexedDB** ACID transactions (ID, active version, permissions, TOFU key, source) |
| Asset Delivery | `file://` URIs and binary reads | `Blob` / `URL.createObjectURL` with explicit lifecycle cleanup (`revokeObjectURL`) |

## 2. Async Host Functions (without `SharedArrayBuffer`)

- **iOS / Android**: `wasmi` always runs on a native background thread (never on the JS thread). When WASM invokes an `async` host function, execution pauses/waits for the JS `Promise` resolution without blocking the UI.
- **Web (no COOP/COEP headers required)**:
  - **Worker <-> Host transport**: `postMessage` RPC with a unique `callId`, response/error correlation, and **`Transferable` (`ArrayBuffer`)** payloads to avoid copying large buffers.
  - **Primary path (JSPI-capable browsers)**: Native WASM using `WebAssembly.Suspending` to suspend/resume the WASM stack while awaiting `postMessage(callId)`.
  - **Automatic fallback path (browsers without JSPI)**:
    - Pure functions (no async host calls) always run on **native WASM**.
    - Functions invoking async host calls run inside the same Worker using resumable `wasmi` (`rnx-wasm`), pausing on host invocation, awaiting `postMessage(callId)` on the event loop, and resuming.
  - Web timeouts: `worker.terminate()` followed by clean Worker recreation.

## 3. WASM Isolation and JS <-> WASM ABI

- **Isolation**: 1 `.wasm` file per function. The runtime caches the compiled immutable `Module` and instantiates a fresh `Store` + `Instance` **per invocation**.
- **Execution limits**: `StoreLimits` (max linear memory and tables), *fuel metering*, and timeout/*epoch* interruption. On Web, module memory sections are inspected at load/install time to reject modules without a `max` or exceeding the configured limit.
- **Linear-memory ABI**: Minimal export contract required from every module (`memory`, `rnx_alloc(size) -> ptr`, `rnx_dealloc(ptr, size)`), compatible with any language compiling to WASM (Rust, C, Zig, TinyGo, AssemblyScript, etc.).
- **Envelope with 3 configurable codecs**:
  - `raw` — Pure binary without serialization (designed for high-volume data, e.g., file/audio/video conversion).
  - `msgpack` — Structured binary (complex objects containing buffers without base64 inflation).
  - `json` — Universal UTF-8 for small/medium payloads.
- Configurable `maxPayloadBytes` limit per app, extension, or call.

## 4. ZIP, Manifest, and Cryptographic Security

- **Real streaming anti-zip-bomb enforcement**: Never trust header `uncompressed_size`; count actual decompressed bytes during streaming and abort immediately when limits are exceeded.
- **Configurable limits**: `maxZipSize`, `maxFileSize`, `maxTotalUncompressedSize`, `maxEntries`, `maxCompressionRatio`, `maxManifestSize`, `maxPathLength`.
- **Structural defenses**: anti-Zip-Slip (reject `..`, absolute paths, `\`, null bytes), reject symlinks, reject duplicate entries, detect Central Directory vs. Local File Header discrepancies, and allow only approved compression methods (`Stored` / `Deflate`; reject encrypted ZIPs).
- **Exact integrity**: Streaming SHA-256 verification for every asset and `.wasm` file; **zero orphan files and zero missing files** relative to `manifest.json`.
- **Host callbacks**: `onManifest`, `onEntry`, `onProgress`, `onSuspicious` with immediate cancellation (`abort`) support.
- **SemVer compatibility**: Strict validation of `requiredLibraryVersion` and `requiredAppVersion`.
- **Ed25519 manifest authenticity** (`manifest.sig`) with 4 configurable policies (`signaturePolicy`):
  - `none` (default) — signature not required.
  - `optional` — verifies signature if present and reports `verified` / `unverified` to the host.
  - `pinned` — requires a valid signature from a host-configured trusted public key.
  - `tofu` (*Trust On First Use*) — trusts the public key on initial install and requires the **same key** on future upgrades of the same `id`.
- **Atomic installation**: Extract and verify in a temporary directory, then atomically promote/rename; clean up completely on error or `abort`.

## 5. Permissions

- Declared in `manifest.json` globally for the extension and optionally per WASM function (least privilege).
- Two-layer enforcement:
  1. **Static linking**: Only host functions permitted for a given `.wasm` module are injected into its `imports`.
  2. **Runtime guard**: Host `onPermissionCheck` callback for dynamic authorization, live revocation, or rate limiting.

## 6. Lifecycle, Repositories, and Profiles

- **`ExtensionManager` / `ExtensionRegistry`**: Tracking by `id`, duplicate detection, atomic upgrades with rollback, anti-downgrade protection, host notification when an upgrade requests new permissions, `enable`/`disable`/`uninstall`, and configurable `verifyOnLoad` (`wasm-only` | `all` | `none`).
- **Repository protocol (`repository.json`)**:
  - URL templates with placeholders: `{{app}}`, `{{library}}`, `{{platform}}`, `{{appId}}`, plus custom variables (e.g., `https://example.com/extensions?a={{app}}&l={{library}}&p={{platform}}`).
  - Streaming download with pre-flight limits and package SHA-256 verification.
  - Operations: `list()`, `search()`, `checkUpdates()`, `installFromRepository()`, and multi-repository support.
- **Configurable profiles / presets**: `balanced`, `assetHeavy`, `dataIntensive`, `computeHeavy`, `strict`. Any limit or policy can be overridden globally, per extension, or per invocation.
