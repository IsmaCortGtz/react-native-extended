<div align="center">

<img src="./assets/icon.svg" width="120" height="120" alt="react-native-extended icon" />

# react-native-extended

**Secure, sandboxed `.zip` extensions with SHA-256 verified assets and 100% isolated WebAssembly functions for iOS, Android, and `react-native-web`.**

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square)](./LICENSE)
[![Docs](https://img.shields.io/badge/docs-VitePress-646CFF.svg?style=flat-square)](https://ismacortgtz.github.io/react-native-extended/)
[![Platforms](https://img.shields.io/badge/platforms-iOS%20%7C%20Android%20%7C%20Web-38BDF8.svg?style=flat-square)](#platform-architecture)
[![React Native](https://img.shields.io/badge/React%20Native-New%20Arch%20%3E%3D%200.76-6366F1.svg?style=flat-square)](#platform-architecture)
[![WASM](https://img.shields.io/badge/WASM-wasmi%20%7C%20Native%20JSPI-A855F7.svg?style=flat-square)](#platform-architecture)
[![Rust](https://img.shields.io/badge/Rust-Edition%202024-F97316.svg?style=flat-square)](#development)
[![Status](https://img.shields.io/badge/status-MVP%20Ready%20(v0.2.1)-22C55E.svg?style=flat-square)](https://ismacortgtz.github.io/react-native-extended/guide/getting-started)

[Documentation](https://ismacortgtz.github.io/react-native-extended/) · [Features](#features) · [Usage](#usage) · [CLI](#cli-react-native-extendedcli) · [Presets & Security](#presets--security) · [Architecture](#platform-architecture) · [Publishing](#publishing) · [License](#license)

</div>

> [!TIP]
> Full React Native integration guides, bundler setup, API reference, and specs live in the [documentation site](https://ismacortgtz.github.io/react-native-extended/).

## Features

- **Cross-Platform Parity**: Single Rust core (`crates/rnx-core`) runs natively on iOS/Android via JSI/`CxxTurboModule` and compiles to WebAssembly (`crates/rnx-wasm`) for `react-native-web` so ZIP/manifest validation behaves identically everywhere.
- **No `SharedArrayBuffer` Required**: On Web, async host functions run over `postMessage` RPC with `Transferable` buffers using **JSPI** (`WebAssembly.Suspending`) and automatically fall back to resumable `wasmi` inside the Web Worker when JSPI is unavailable.
- **Streaming Anti-Zip-Bomb Validation**: Real decompressed byte counting (never trusting spoofed headers), configurable per-file/total/entry/ratio/manifest limits, Zip Slip and symlink rejection, duplicate entry detection, and live abortable host callbacks.
- **Strict Integrity & Optional Signing**: Streaming SHA-256 verification for every asset and `.wasm` module (zero orphans, zero missing files), SemVer checks for both library and host app, and optional Ed25519 manifest signing (`none`, `optional`, `pinned`, `tofu`).
- **100% Isolated WASM Execution**: One `.wasm` module per function, immutable compiled module caching, and a fresh `Store`/`Instance` per invocation with fuel metering, memory limits, and timeout interruption.
- **Language-Agnostic ABI with High-Throughput `raw` Mode**: Linear-memory ABI (`rnx_alloc`/`rnx_dealloc`/`rnx_invoke`) supporting `raw` (zero-serialization binary buffers for heavy workloads like file conversion), `msgpack`, and `json`.
- **Two-Layer Permissions**: Static import filtering per extension/function plus a dynamic runtime `onPermissionCheck` hook.
- **Lifecycle & Remote Repositories**: Tracking by `id`, atomic upgrades with rollback, anti-downgrade protection, new-permission alerts, and repository URL templates (`?a={{app}}&l={{library}}&p={{platform}}`).

## Usage

### Installation

```bash
pnpm add react-native-extended
# Optional CLI for building, signing, and verifying extensions
pnpm add -D @react-native-extended/cli
```

### 1. Initialize `ExtensionManager` and Register Host Functions

On **iOS & Android** (`src/extensions.ts`):

```ts
import { Platform } from "react-native";
import {
  ExtensionManager,
  createNativeRuntimeAdapter,
  native,
} from "react-native-extended";

const runtime = new native.NativeExtensionRuntime({
  appVersion: "1.4.0",
});

export const manager = new ExtensionManager({
  appVersion: "1.4.0",
  appId: "com.example.app",
  preset: "balanced",
  signaturePolicy: "tofu",
  limits: {
    maxFileSize: 50 * 1024 * 1024,
  },
  adapter: createNativeRuntimeAdapter(
    runtime,
    Platform.OS === "ios" ? "ios" : "android",
  ),
  onPermissionCheck: async ({ extensionId, functionName, permission }) => {
    return permission !== "network.fetch" || userApproved(extensionId, functionName);
  },
});

manager.registerHostFunction("storage.getItem", {
  permission: "storage.read",
  codec: "json",
  handler: async (key: unknown) => loadValueFromAppStorage(String(key)),
});
```

On **`react-native-web`** (`src/extensions.web.ts`), swap in `createWebRuntimeAdapter`:

```ts
import {
  ExtensionManager,
  createWebRuntimeAdapter,
} from "react-native-extended";
import { WebExtensionRuntime } from "react-native-extended/web";

const runtime = new WebExtensionRuntime({
  appVersion: "1.4.0",
  rnxWasmJsUrl: new URL("react-native-extended/wasm", import.meta.url).href,
  rnxWasmBinaryUrl: new URL(
    "react-native-extended/wasm/rnx_wasm_bg.wasm",
    import.meta.url,
  ).href,
  workerFactory: () =>
    new Worker(new URL("react-native-extended/worker", import.meta.url), {
      type: "module",
    }),
});

export const manager = new ExtensionManager({
  appVersion: "1.4.0",
  appId: "com.example.app",
  preset: "balanced",
  signaturePolicy: "tofu",
  adapter: createWebRuntimeAdapter(runtime),
});
```

### 2. Install and Validate a `.zip` Extension

```ts
const installed = await manager.installFromFile("file:///path/to/my-extension.zip", {
  onManifest: (manifest, signature) => {
    console.log(`Installing ${manifest.id}@${manifest.version} (${signature.status})`);
  },
  onProgress: ({ processedEntries, totalBytes }) => {
    console.log(`Entries: ${processedEntries}, Bytes: ${totalBytes}`);
  },
  onSuspicious: (warning, abort) => {
    if (warning.severity === "high") {
      abort(); // Stops streaming extraction immediately and cleans up temp files
    }
  },
});
```

*(On Web, use `manager.installFromBytes(zipBytes, options)`.)*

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
const converted = await manager.call<Uint8Array, Uint8Array>(
  installed.id,
  "convertAudio",
  rawBytes,
  {
    codec: "raw",
    maxPayloadBytes: 128 * 1024 * 1024,
  },
);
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

## CLI (`@react-native-extended/cli`)

Scaffold, pack, sign, and verify extensions written in Rust or AssemblyScript:

```bash
rnx init ./my-ext --id com.example.myext --template rust
rnx keygen --out ./signing-key.json
rnx pack --dir ./my-ext --out ./dist/my-ext.zip --key ./signing-key.json
rnx verify --zip ./dist/my-ext.zip --app-version 1.0.0 --policy pinned --trusted-key "<BASE64_PUBKEY>"
```

## Presets & Security

Every limit and runtime policy can be adjusted globally, per extension, or per call:

| Preset | Intended Workload | Highlights |
| --- | --- | --- |
| `balanced` | General-purpose apps | Moderate ZIP, memory, payload, and fuel limits |
| `assetHeavy` | Themes, media packs, audio/video | Higher file/total asset limits, stricter WASM compute limits |
| `dataIntensive` | File conversion, batch binary processing | Large `raw` payload ceilings and tuned buffer transfers |
| `computeHeavy` | Filters, parsers, simulations | Larger fuel/timeout budgets with tight permission defaults |
| `strict` | High-security / regulated ecosystems | Minimal resource ceilings, `verifyOnLoad: "all"`, and `pinned` Ed25519 signing |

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
| Registry / Catalog | Atomic `registry.json` | **IndexedDB** (ACID transactions) |
| Asset Delivery | `file://` URIs & binary reads | `Blob` / `URL.createObjectURL` with explicit cleanup |

## Publishing

| Package | Registry | Notes |
| --- | --- | --- |
| `react-native-extended` | npm | Bundles `dist/`, `wasm/`, `cpp/`, `android/`, `ios/`, `codegen/`, Podspec, and autolinking config |
| `@react-native-extended/cli` | npm | Bundles `bin/rnx.mjs` and compiled `dist/` CLI commands |
| `rnx-core` | crates.io | Published first (no local path deps) |
| `rnx-ffi` | crates.io | Published after `rnx-core` |
| `rnx-wasm` | crates.io | Published after `rnx-core` |

Verify all npm tarballs and Rust crate packages locally before tagging a release:

```bash
pnpm wasm:build
pnpm pack:check
```

Push a `v*` tag (e.g., `v0.1.0`) to trigger [`.github/workflows/release.yml`](./.github/workflows/release.yml), which uses **OIDC Trusted Publishing** for both **npm** and **crates.io** inside the GitHub `release` environment — no long-lived `NPM_TOKEN` or `CARGO_REGISTRY_TOKEN` secrets required.

> **First-time bootstrap:** Both npmjs.com and crates.io require each brand-new package/crate name to be published manually once before linking its GitHub Actions Trusted Publisher (`release.yml`, environment `release`). After that initial publish, revoke any temporary local token and let CI handle all future releases.

## Development

### Monorepo Layout

| Path | Description |
| --- | --- |
| `crates/rnx-core` | Streaming ZIP validator, SHA-256, Ed25519, SemVer, and `wasmi` runtime |
| `crates/rnx-ffi` | C FFI bridge for React Native New Architecture (iOS / Android) |
| `crates/rnx-wasm` | `rnx-core` compiled to WebAssembly for Web validation parity and resumable fallback |
| `packages/react-native-extended` | Unified TypeScript API, presets, repository client, and platform adapters |
| `packages/cli` | CLI to initialize, pack, sign, and verify extensions |
| `examples/rn-app` | Minimal React Native New Architecture example app |
| `docs/` | VitePress documentation site and formal specifications (`docs/spec/`) |

### Common Commands

| Command | Description |
| --- | --- |
| `pnpm format` | Format JS/TS/JSON/TOML files with `oxfmt` |
| `pnpm lint` | Lint JS/TS files with `oxlint` |
| `pnpm build` | Build TypeScript packages (`dist/` + `.d.ts`) |
| `pnpm typecheck` | Run TypeScript type checks across workspace packages |
| `pnpm rust:fmt` / `pnpm rust:clippy` / `pnpm rust:test` | Rust formatting, linting (`-D warnings`), and tests |
| `pnpm check` | Full format, lint, build, typecheck, and Rust check suite |
| `pnpm test` | Run core, native adapter, and CLI tests |
| `pnpm test:ffi` | Compile and run C11 and C++20 host tests against `librnx_ffi.a` |
| `pnpm wasm:build` / `pnpm wasm:smoke` | Build and smoke-test `rnx-wasm` (syncs to `packages/react-native-extended/wasm/`) |
| `pnpm test:web` | Run headless Chrome browser suite (no `COOP`/`COEP`) |
| `pnpm build:android` / `pnpm build:ios` | Cross-compile native static libraries (`--dry-run` supported) |
| `pnpm docs:dev` / `pnpm docs:build` | Run or build the VitePress documentation site |
| `pnpm pack:check` | Verify npm tarballs and Rust crates before publishing |

### Contributing Guidelines

- **English only**: All source code, comments, commit messages, docs, and agent files are written in English.
- **CLI-only formatting**: Always format code using `pnpm format` (`oxfmt`) and `cargo fmt --all`.
- **Commits**: Use short, atomic **Conventional Commits** (`<type>(<scope>): <summary>`). See [agent_docs/git_workflow.md](./agent_docs/git_workflow.md).

## License

[MIT](./LICENSE) © 2026 IsmaCortGtz
