# TypeScript API Reference

Core exports and the `native` namespace come from `"react-native-extended"`. Platform-specific runtimes are exposed via `"react-native-extended/native"` and `"react-native-extended/web"` (the Web runtime is intentionally excluded from the root entrypoint so Metro never traverses Web-only dynamic imports on iOS/Android).

## `ExtensionManager`

Central coordinator for installation, lifecycle, host functions, presets, repositories, and WASM execution.

### Key Constructor Options

| Option | Type | Description |
| --- | --- | --- |
| `appVersion` | `string` | Host application SemVer version. |
| `adapter` | `RuntimeAdapter` | Created via `createNativeRuntimeAdapter()` or `createWebRuntimeAdapter()`. |
| `libraryVersion` | `string?` | Defaults to `LIBRARY_VERSION`. |
| `appId` | `string?` | Used for repository `{{appId}}` template expansion. |
| `preset` | `PresetName?` | `"balanced"` (default), `"assetHeavy"`, `"dataIntensive"`, `"computeHeavy"`, `"strict"`. |
| `limits` | `Partial<ValidationLimits>?` | Global ZIP/manifest limit overrides. |
| `runtimeLimits` | `Partial<RuntimeLimits>?` | Global WASM execution limit overrides. |
| `signaturePolicy` | `SignaturePolicyInput?` | `"none"`, `"optional"`, `"tofu"`, `"pinned"`, or structured object. |
| `trustedPublicKeys` | `string[]?` | Base64 32-byte Ed25519 public keys used with `"pinned"`. |
| `onPermissionCheck` | `PermissionCheckFn?` | Dynamic runtime authorization hook. |
| `onPermissionChange` | `PermissionChangeHandler?` | Approval hook for newly requested permissions during upgrades. |

### Methods

- **Install & Upgrade**: `installFromFile(zipPath, opts?)`, `upgradeFromFile(zipPath, opts?)`, `installFromBytes(zipBytes, opts?)`, `upgradeFromBytes(zipBytes, opts?)`, `installFromUrl(url, opts?)`, `installFromRepository(id, opts?)`
- **Lifecycle**: `getExtension(id)`, `listExtensions()`, `enable(id)`, `disable(id)`, `uninstall(id)`, `dispose()`
- **Assets & Execution**: `getAssetUri(id, path, verifyOnLoad?)`, `readAssetBytes(id, path, verifyOnLoad?)`, `revokeAssetUri(uri)`, `call(extensionId, functionName, input, opts?)`
- **Host Functions & Config**: `registerHostFunction(name, opts)`, `setPermissionChecker(fn)`, `setExtensionOverride(id, override | null)`, `getResolvedConfig(id?)`
- **Repositories**: `addRepository(config)`, `removeRepository(id)`, `getRepositories()`, `list(opts?)`, `search(query, opts?)`, `checkUpdates(opts?)`

## Platform Adapters & Runtimes

- `native.NativeExtensionRuntime` — CxxTurboModule / JSI wrapper managing OS private sandbox storage, `verifyOnLoad`, and non-blocking Rust worker execution.
- `createNativeRuntimeAdapter(runtime, platform)` — Connects `NativeExtensionRuntime` to `ExtensionManager`.
- `WebExtensionRuntime` (from `"react-native-extended/web"`) — Web adapter wrapping `rnx-wasm` validator, OPFS + IndexedDB storage, Blob URL cleanup, and Web Worker pool (JSPI + resumable `wasmi` fallback).
- `createWebRuntimeAdapter(runtime)` — Connects `WebExtensionRuntime` to `ExtensionManager`.

## Helpers & Sub-Modules

- `ExtensionRegistry` — Duplicate checks, anti-downgrade, permission diffs, and TOFU continuity.
- `RepositoryClient` — Multi-repository catalog fetching, URL template expansion, and verified streaming downloads.
- `PRESET_VALIDATION_LIMITS`, `PRESET_RUNTIME_LIMITS`, `resolveValidationConfig()`, `resolveRuntimeConfig()`, `validateValidationLimits()`, `validateRuntimeLimits()`, `validateSignaturePolicy()`.
- `parseSemver()`, `compareSemver()`, `satisfiesSemverRange()`.
- `encodePayload()`, `decodePayload()`, `codecToNumber()`, `codecFromNumber()`.
- `RnxError` — Typed cross-platform error class with `code`, `numericCode`, `category`, `message`, and `details`.
