# Core Concepts

Understanding four building blocks makes integrating `react-native-extended` straightforward.

## 1. Extension Package Layout (`.zip`)

An extension is a standard PKZIP 2.0 archive with a strict root contract:

```text
my-extension.zip
├── manifest.json          # Metadata, SemVer ranges, permissions, SHA-256 hashes
├── manifest.sig           # Optional Ed25519 signature over exact manifest.json bytes
├── assets/
│   └── cover.png          # Verified static assets (no orphans, no missing files)
└── wasm/
    └── analyzeText.wasm   # One standalone .wasm module per function
```

Every file inside the archive must be declared in `manifest.json` with its exact uncompressed byte `size` and SHA-256 digest. Undeclared (orphan) files and missing files are rejected before installation finishes.

## 2. Strict Function Isolation

Unlike script-based plugin systems that share one runtime:

- **One `.wasm` per function**: Functions cannot read each other's memory or globals.
- **Immutable module cache**: Bytecode is validated and compiled once per `(extensionId, functionName, sha256)`.
- **Fresh `Store` and `Instance` per call**: Every invocation starts from a clean slate with explicit memory, table, fuel, and timeout budgets.

If an extension needs persistence across calls, it must request a permission and call a host function that your app explicitly registers.

## 3. Non-Blocking Async Host Calls (No `SharedArrayBuffer`)

Extensions often need async app capabilities (storage, auth tokens, API calls).

- **iOS & Android**: `wasmi` always executes on a dedicated Rust worker thread—never on the React Native JS thread. When WASM invokes an async host function, the worker thread waits while your JS `Promise` resolves and the UI stays responsive.
- **Web**: Each call runs inside an isolated Web Worker using `postMessage` RPC with `Transferable` `ArrayBuffer` payloads.
  - On browsers supporting **JSPI** (`WebAssembly.Suspending`), native WASM suspends cleanly across async calls.
  - On browsers without JSPI (such as Safari), pure functions still run on **native WASM**, while functions that invoke async host calls automatically fall back to resumable **`wasmi`** inside the same Worker.

No `COOP` or `COEP` HTTP headers are required.

## 4. Platform Architecture Matrix

| Concern | iOS & Android (`>= 0.76`) | Web (`react-native-web`) |
| --- | --- | --- |
| Bridge | CxxTurboModule / JSI → `rnx-ffi` | TypeScript adapter + Web Worker pool |
| WASM engine | `wasmi` (pure Rust interpreter, iOS W^X safe) | Native WASM + JSPI (fallback: resumable `wasmi`) |
| ZIP & manifest validator | Native `rnx-core` (streaming from disk) | `rnx-wasm` (`rnx-core` compiled to WASM) |
| File storage | OS private sandbox filesystem | OPFS (Origin Private File System) |
| Registry | Atomic `registry.json` | IndexedDB ACID transactions |
| Asset URIs | `file://` URIs | Managed `Blob` URLs (`revokeObjectURL` cleanup) |
