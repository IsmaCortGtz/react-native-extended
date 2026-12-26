<div align="center">

<img src="./assets/icon.svg" width="120" height="120" alt="react-native-extended icon" />

# react-native-extended

**Secure, sandboxed `.zip` extensions with SHA-256 verified assets and 100% isolated WebAssembly functions for iOS, Android, and `react-native-web`.**

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square)](./LICENSE)
[![Platforms](https://img.shields.io/badge/platforms-iOS%20%7C%20Android%20%7C%20Web-38BDF8.svg?style=flat-square)](#platform-architecture)
[![React Native](https://img.shields.io/badge/React%20Native-New%20Arch%20%3E%3D%200.76-6366F1.svg?style=flat-square)](#platform-architecture)
[![WASM](https://img.shields.io/badge/WASM-wasmi%20%7C%20Native%20JSPI-A855F7.svg?style=flat-square)](#platform-architecture)
[![Rust](https://img.shields.io/badge/Rust-Edition%202024-F97316.svg?style=flat-square)](#development)
[![Status](https://img.shields.io/badge/status-Early%20Development-FACC15.svg?style=flat-square)](#development)

[Features](#features) · [Usage](#usage) · [Presets & Security](#presets--security) · [Architecture](#platform-architecture) · [Development](#development) · [License](#license)

</div>

> [!NOTE]
> `react-native-extended` is currently in active early development (Phase 0). The monorepo scaffolding is ready, and the usage examples below reflect the target public API being built under [Plan 0001](./agent_docs/plans/0001-core-architecture-mvp.md).

## Features

- **Cross-Platform Parity**: Single Rust core (`crates/rnx-core`) runs natively on iOS/Android via JSI/`CxxTurboModule` and compiles to WebAssembly (`crates/rnx-wasm`) for `react-native-web` so ZIP/manifest validation behaves identically everywhere.
- **No `SharedArrayBuffer` Required**: On Web, async host functions run over `postMessage` RPC with `Transferable` buffers using **JSPI** (`WebAssembly.Suspending`) and automatically fall back to resumable `wasmi` inside the Web Worker when JSPI is unavailable.
- **Streaming Anti-Zip-Bomb Validation**: Real decompressed byte counting (never trusting spoofed headers), configurable per-file/total/entry/ratio/manifest limits, Zip Slip and symlink rejection, duplicate entry detection, and live abortable host callbacks.
- **Strict Integrity & Optional Signing**: Streaming SHA-256 verification for every asset and `.wasm` module (zero orphans, zero missing files), SemVer checks for both library and host app, and optional Ed25519 manifest signing (`none`, `optional`, `pinned`, `tofu`).
- **100% Isolated WASM Execution**: One `.wasm` module per function, immutable compiled module caching, and a fresh `Store`/`Instance` per invocation with fuel metering, memory limits, and timeout interruption.
- **Language-Agnostic ABI with High-Throughput `raw` Mode**: Linear-memory ABI (`rnx_alloc`/`rnx_dealloc`) supporting `raw` (zero-serialization binary buffers for heavy workloads like file conversion), `msgpack`, and `json`.
- **Two-Layer Permissions**: Static import filtering per extension/function plus a dynamic runtime `onPermissionCheck` hook.
- **Lifecycle & Remote Repositories**: Tracking by `id`, atomic upgrades with rollback, anti-downgrade protection, new-permission alerts, and repository URL templates (`?a={{app}}&l={{library}}&p={{platform}}`).

## Usage

### Installation

```bash
pnpm add react-native-extended
```

### 1. Initialize `ExtensionManager` and Register Host Functions

```ts
import { ExtensionManager } from "react-native-extended";

const manager = new ExtensionManager({
  appVersion: "1.4.0",
  appId: "com.example.app",
  preset: "balanced",
  signaturePolicy: "tofu",
  limits: {
    maxFileSize: 50 * 1024 * 1024, // Override preset limit per app
  },
  onPermissionCheck: async ({ extensionId, fnName, permission }) => {
    // Allow dynamic authorization, live revocation, or rate limiting
    return permission !== "network.fetch" || userApproved(extensionId, fnName);
  },
});

// Expose a custom async JS/TS API to authorized WASM functions
manager.registerHostFunction("storage.getItem", {
  permission: "storage.read",
  codec: "json",
  handler: async (key: string) => {
    return loadValueFromAppStorage(key);
  },
});
```

### 2. Install and Validate a `.zip` Extension

```ts
const installed = await manager.installFromFile("file:///path/to/my-extension.zip", {
  onManifest: async (manifest) => {
    console.log(`Installing ${manifest.id} v${manifest.version} by ${manifest.author}`);
  },
  onProgress: ({ processedEntries, totalBytes }) => {
    console.log(`Entries: ${processedEntries}, Bytes: ${totalBytes}`);
  },
  onSuspicious: async (warning, abort) => {
    console.warn("Suspicious package detected:", warning.code, warning.detail);
    if (warning.severity === "high") {
      abort(); // Stops streaming extraction immediately and cleans up temp files
    }
  },
});
```

### 3. Access Verified Assets and Execute Isolated WASM Functions

```ts
// Verified asset URI (file:// on mobile, managed Blob URL on Web)
const imageUri = await manager.getAssetUri(installed.id, "assets/cover.png");
const rawBytes = await manager.readAssetBytes(installed.id, "assets/preset.bin");

// Call a structured JSON function
const summary = await manager.call<{ text: string }, { words: number }>(
  installed.id,
  "analyzeText",
  { text: "Hello from isolated WASM" },
  { codec: "json" },
);

// Call a high-throughput raw binary function (no JSON/base64 serialization)
const converted = await manager.call<Uint8Array, Uint8Array>(installed.id, "convertAudio", rawBytes, {
  codec: "raw",
  maxPayloadBytes: 128 * 1024 * 1024,
});
```

### 4. Remote Repositories and Updates

```ts
manager.addRepository({
  id: "official",
  urlTemplate: "https://example.com/extensions?a={{app}}&l={{library}}&p={{platform}}",
});

const catalog = await manager.list({ repositoryId: "official" });
const updates = await manager.checkUpdates();

for (const update of updates) {
  await manager.installFromRepository(update.id, {
    onPermissionChange: async (addedPermissions) => {
      return confirmNewPermissions(update.id, addedPermissions);
    },
  });
}
```

## Presets & Security

### Configuration Presets

Every limit and runtime policy can be adjusted globally, per extension, or per call:

| Preset | Intended Workload | Highlights |
| --- | --- | --- |
| `balanced` | General-purpose apps | Moderate ZIP, memory, payload, and fuel limits |
| `assetHeavy` | Themes, media packs, audio/video | Higher file/total asset limits, stricter WASM compute limits |
| `dataIntensive` | File conversion, batch binary processing | Large `raw` payload ceilings and tuned buffer transfers |
| `computeHeavy` | Filters, parsers, simulations | Larger fuel/timeout budgets with tight permission defaults |
| `strict` | High-security / regulated ecosystems | Minimal resource ceilings and conservative validation thresholds |

### Ed25519 Signature Policies

| Policy | Behavior |
| --- | --- |
| `none` | *(Default)* Does not require a manifest signature; SHA-256 and sandbox limits still apply |
| `optional` | Verifies `manifest.sig` when present and reports `verified` / `unverified` to the host |
| `pinned` | Requires a valid signature from a host-configured list of trusted public keys |
| `tofu` | Trusts the author key on first install and enforces the **same key** on future upgrades of that `id` |

## Platform Architecture

| Concern | iOS / Android (RN New Arch >= 0.76) | Web (`react-native-web`) |
| --- | --- | --- |
| Bridge / Host | **CxxTurboModule / JSI** linked to `crates/rnx-ffi` | TS adapter + isolated Web Worker pool |
| WASM Runtime | **`wasmi`** (pure Rust interpreter, iOS W^X safe) | **Native WASM** + JSPI (fallback: resumable `wasmi`) |
| ZIP / Manifest Validator | Native `crates/rnx-core` (streaming from disk) | `crates/rnx-wasm` (`rnx-core` compiled to WASM) |
| File Storage | Private OS sandbox filesystem | **OPFS** (Origin Private File System) |
| Registry / Catalog | Managed in private storage | **IndexedDB** (ACID transactions) |
| Asset Delivery | `file://` URIs & binary reads | `Blob` / `URL.createObjectURL` with explicit cleanup |

## Development

### Prerequisites

- **Node.js** `>= 24`
- **pnpm** (`corepack enable` or standalone install)
- **Rust** toolchain (`rustc`, `cargo`, `rustfmt`, `clippy`)
- Optional for platform builds:
  - `wasm32-unknown-unknown` target (Web WASM core)
  - Android NDK + Android Rust targets
  - macOS / Xcode (iOS `.xcframework`)

### Monorepo Layout

| Path | Description |
| --- | --- |
| `crates/rnx-core` | Streaming ZIP validator, SHA-256, Ed25519, SemVer, and `wasmi` runtime |
| `crates/rnx-ffi` | C FFI bridge for React Native New Architecture (iOS / Android) |
| `crates/rnx-wasm` | `rnx-core` compiled to WebAssembly for Web validation parity and resumable fallback |
| `packages/react-native-extended` | Unified TypeScript API, presets, repository client, and platform adapters |
| `packages/cli` | CLI to initialize, pack, sign, and verify extensions |

### Setup and Verification

```bash
pnpm install
pnpm check
```

Common commands:

| Command | Description |
| --- | --- |
| `pnpm format` | Format JS/TS/JSON/TOML files with `oxfmt` |
| `pnpm format:check` | Verify formatting with `oxfmt --check` |
| `pnpm lint` | Lint JS/TS files with `oxlint` |
| `pnpm typecheck` | Run TypeScript type checks across workspace packages |
| `pnpm rust:fmt` | Format all Rust crates with `cargo fmt --all` |
| `pnpm rust:clippy` | Lint Rust workspace with `-D warnings` |
| `pnpm rust:test` | Run all Rust unit and integration tests |
| `pnpm check` | Run all format, lint, typecheck, and Rust test checks |

### Contributing Guidelines

- **English only**: All source code, comments, commit messages, docs, and agent files are written in English.
- **CLI-only formatting**: Always format code using `pnpm format` (`oxfmt`) and `cargo fmt --all`.
- **Commits**: Use short, atomic **Conventional Commits** (`<type>(<scope>): <summary>`). See [agent_docs/git_workflow.md](./agent_docs/git_workflow.md).

## License

[MIT](./LICENSE) © 2026 IsmaCortGtz
