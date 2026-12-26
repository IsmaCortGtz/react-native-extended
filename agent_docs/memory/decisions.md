# Architectural Decision Records (ADRs)

Record of confirmed decisions. Do not revert or contradict an `Accepted` decision without explicit user approval.

---

## ADR-001: Cross-platform WASM runtime (`wasmi` + native Web WASM)
- **Date**: 2026-12-26
- **Status**: Accepted
- **Decision**: Use `wasmi` (pure Rust interpreter) on iOS and Android, and native WebAssembly inside an isolated Web Worker on `react-native-web`.
- **Reason**: Apple prohibits JIT (`W^X`) in standard iOS apps; `wasmi` requires no JIT and provides precise fuel/memory controls. On Web, native WASM in a Worker delivers peak performance without blocking the UI thread.
- **Consequences**: A shared Rust core crate (`crates/rnx-core`) is reused across mobile and Web (see ADR-003 and ADR-006).

## ADR-002: Strict isolation (1 `.wasm` per function, ephemeral `Store`/`Instance`)
- **Date**: 2026-12-26
- **Status**: Accepted
- **Decision**: Each extension function is an independent `.wasm` module. The runtime caches the compiled immutable `Module` and creates a brand-new `Store` + `Instance` on every invocation.
- **Reason**: Guarantee 100% state/memory isolation between functions and calls without paying recompilation cost on each invocation.
- **Consequences**: No implicit persistent global WASM state across calls; persistence must explicitly go through authorized host functions.

## ADR-003: Async host functions on Web without `SharedArrayBuffer`
- **Date**: 2026-12-26
- **Status**: Accepted
- **Decision**: Do not require `SharedArrayBuffer` or `COOP`/`COEP` HTTP headers. On Web, use `postMessage` RPC with a unique `callId` and `Transferable` (`ArrayBuffer`) payloads. To suspend/resume WASM across async host calls, use **JSPI** (`WebAssembly.Suspending`) as the primary native-WASM path and automatically fall back to resumable **`wasmi`** (inside the same Worker) on browsers without JSPI. Pure functions (no async host calls) always run on native WASM.
- **Reason**: Universal browser compatibility (including Safari) without requiring special server headers.
- **Consequences**: `crates/rnx-wasm` bundles the resumable `wasmi` engine to load on demand only when JSPI is unavailable and the function calls async host functions.

## ADR-004: Universal linear-memory ABI with `raw`, `msgpack`, and `json` codecs
- **Date**: 2026-12-26
- **Status**: Accepted
- **Decision**: Standardize Host <-> WASM communication through linear memory (`memory`, `rnx_alloc(size) -> ptr`, `rnx_dealloc(ptr, size)`) with an envelope supporting 3 codecs: `raw` (pure binary), `msgpack` (structured binary), and `json` (UTF-8).
- **Reason**: Works with any language compiling to WASM (Rust, C, Zig, TinyGo, AssemblyScript, etc.) and optimizes high-volume binary transfers (e.g., file conversion) by avoiding serialization or base64 overhead.
- **Consequences**: Every extension must export `memory`, `rnx_alloc`, and `rnx_dealloc` (templates/helpers will be provided via the CLI).

## ADR-005: Ed25519 manifest authenticity with 4 configurable policies
- **Date**: 2026-12-26
- **Status**: Accepted
- **Decision**: In addition to mandatory SHA-256 hashes for every file declared in `manifest.json`, support optional Ed25519 cryptographic signing (`manifest.sig`) with 4 configurable policies (`signaturePolicy`): `none` (default), `optional`, `pinned`, and `tofu` (*Trust On First Use*).
- **Reason**: SHA-256 hashes inside the manifest detect corruption but cannot stop an attacker from altering a file and recalculating its hash. Ed25519 authenticates the entire manifest without forcing a single trust model on every app.
- **Consequences**: Under `tofu`, the local registry must store the trusted public key per installed `id` to enforce the same key on future upgrades.

## ADR-006: ZIP validator parity by compiling `rnx-core` to WASM on Web
- **Date**: 2026-12-26
- **Status**: Accepted
- **Decision**: Compile the same Rust crate (`crates/rnx-core`) to WebAssembly (`crates/rnx-wasm`) so Web executes the exact same ZIP, manifest, SemVer, SHA-256, and Ed25519 validation logic as iOS and Android.
- **Reason**: Prevent security discrepancies and duplicated bugs between a native Rust validator and a separate TypeScript implementation.
- **Consequences**: Requires `wasm32-unknown-unknown` and `wasm-bindgen` in Phase 3; the adversarial test suite verifies identical behavior across platforms.

## ADR-007: React Native New Architecture and library-managed storage (OPFS + IndexedDB on Web)
- **Date**: 2026-12-26
- **Status**: Accepted
- **Decision**: Target React Native **New Architecture** only (JSI / `CxxTurboModule`, RN >= 0.76). The library manages all extension storage: OS private sandbox filesystem on iOS/Android, and on Web a combination of **OPFS** (streaming binary/asset files) + **IndexedDB** (ACID transactional registry for installed extensions, versions, permissions, and TOFU keys).
- **Reason**: JSI/CxxTurboModule eliminates bridge serialization bottlenecks and enables streaming from disk plus bidirectional Rust <-> JS callbacks. On Web, OPFS provides near-native file performance while IndexedDB ensures ACID integrity during upgrades.
- **Consequences**: An internal `StorageBackend` interface is exposed and `URL.createObjectURL` cleanup is managed to prevent Web memory leaks.

## ADR-008: Lifecycle by `id`, repository protocol, and configurable profiles
- **Date**: 2026-12-26
- **Status**: Accepted
- **Decision**: The library tracks extensions by `id` (duplicates, atomic upgrades with rollback, anti-downgrade, permission-change alerts on upgrade), supports remote repositories defined via URL templates (`{{app}}`, `{{library}}`, `{{platform}}`, `{{appId}}`, custom), and provides presets (`balanced`, `assetHeavy`, `dataIntensive`, `computeHeavy`, `strict`) overridable globally, per extension, or per invocation.
- **Reason**: Maximize convenience for apps with widely differing workloads (heavy assets, high binary throughput, or intensive compute) while maintaining configurable security controls.
- **Consequences**: `repository.json` and preset specifications are finalized in `0001/P0.1`.

## ADR-009: English-only repository content
- **Date**: 2026-12-26
- **Status**: Accepted
- **Decision**: ALL generated repository content — source code, comments, commit messages, documentation, and all AI/agent files (`AGENTS.md`, `agent_docs/*`) — MUST always be written in English, regardless of the language used in chat with the user.
- **Reason**: Maintain a single consistent language across code, git history, contributor docs, and multi-agent context.
- **Consequences**: Existing docs initialized in Spanish were translated to English immediately on day 0.

## ADR-010: Deterministic CLI linting and formatting
- **Date**: 2026-12-26
- **Status**: Accepted
- **Decision**: Use **`oxlint`** and **`oxfmt`** for JS/TS linting and formatting, and **`rustfmt`** (`cargo fmt`) and **`clippy`** (`cargo clippy`) for Rust. Code formatting MUST always be performed by these CLI tools and never manually by agents.
- **Reason**: Eliminates subjective formatting churn, keeps diffs deterministic across agents/models, and saves LLM context budget.
- **Consequences**: Root scripts (`pnpm lint`, `pnpm format`, `pnpm format:check`, `pnpm rust:fmt`, `pnpm rust:clippy`) are mandatory verification gates.
