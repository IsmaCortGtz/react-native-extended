# Typed Error Catalog

Canonical error identifiers, numeric codes, categories, and wire JSON format shared across `rnx-core`, `rnx-ffi`, `rnx-wasm`, and `packages/react-native-extended`.

## Wire Representation

Every error crossing the Rust ↔ FFI / WASM ↔ TypeScript boundary serializes as:

```json
{
  "code": "ZIP_ENTRY_SIZE_LIMIT_EXCEEDED",
  "numericCode": 1009,
  "category": "zip",
  "message": "Entry 'assets/big.bin' exceeded maxFileSize limit",
  "details": {
    "path": "assets/big.bin",
    "limit": 10485760,
    "actual": 10485761
  }
}
```

- `code` — Stable `SCREAMING_SNAKE_CASE` string identifier.
- `numericCode` — Stable integer code grouped by category range (for C FFI / compact transport).
- `category` — One of `zip`, `manifest`, `signature`, `wasm`, `lifecycle`, `repository`, `config`.
- `message` — Concise, English human-readable description.
- `details` — Optional JSON object with machine-readable context (omitted when empty).

## 1000–1099 — `zip` (Archive Validation & Anti-Zip-Bomb)

| Numeric | Code | Trigger | Key `details` Fields |
| --- | --- | --- | --- |
| `1001` | `ZIP_INVALID_ARCHIVE` | Corrupt archive structure, missing EOCD, invalid deflate stream, or CRC-32 mismatch. | `reason`, `path?` |
| `1002` | `ZIP_ENCRYPTED_NOT_ALLOWED` | Entry has general-purpose bit 0 (encrypted) set. | `path` |
| `1003` | `ZIP_UNSUPPORTED_COMPRESSION` | Compression method is not `Stored` (`0`) or `Deflate` (`8`). | `path`, `method` |
| `1004` | `ZIP_SLIP_PATH_REJECTED` | Path contains `..`, leading `/`, `\`, null byte, or invalid normalized segment. | `path` |
| `1005` | `ZIP_SYMLINK_REJECTED` | Entry Unix file mode marks it as a symbolic link (`0o120000`). | `path`, `mode` |
| `1006` | `ZIP_DUPLICATE_ENTRY` | Two entries normalize to the same archive path. | `path` |
| `1007` | `ZIP_HEADER_DISCREPANCY` | Local File Header disagrees with Central Directory (path, CRC-32, sizes, or compression method). | `path`, `field`, `lfhValue`, `cdValue` |
| `1008` | `ZIP_ARCHIVE_SIZE_LIMIT_EXCEEDED` | Input `.zip` file size exceeds `maxZipSize`. | `limit`, `actual` |
| `1009` | `ZIP_ENTRY_SIZE_LIMIT_EXCEEDED` | Actual streamed decompressed bytes of a single entry exceed `maxFileSize`. | `path`, `limit`, `actual` |
| `1010` | `ZIP_TOTAL_SIZE_LIMIT_EXCEEDED` | Cumulative streamed decompressed bytes exceed `maxTotalUncompressedSize`. | `limit`, `actual` |
| `1011` | `ZIP_ENTRY_COUNT_LIMIT_EXCEEDED` | Total number of archive entries exceeds `maxEntries`. | `limit`, `actual` |
| `1012` | `ZIP_COMPRESSION_RATIO_EXCEEDED` | Decompressed-to-compressed ratio exceeds `maxCompressionRatio` after `minBytesForRatioCheck`. | `path`, `limit`, `actual` |
| `1013` | `ZIP_PATH_LENGTH_LIMIT_EXCEEDED` | Entry path byte length exceeds `maxPathLength`. | `path`, `limit`, `actual` |
| `1014` | `ZIP_MANIFEST_SIZE_LIMIT_EXCEEDED` | `manifest.json` (or `manifest.sig`) exceeds `maxManifestSize` (or `maxSignatureSize`). | `path`, `limit`, `actual` |

## 1100–1199 — `manifest` (Schema, SemVer & File Integrity)

| Numeric | Code | Trigger | Key `details` Fields |
| --- | --- | --- | --- |
| `1101` | `MANIFEST_MISSING` | Archive does not contain a root `manifest.json` entry. | — |
| `1102` | `MANIFEST_INVALID_JSON` | `manifest.json` is not valid UTF-8 or valid JSON. | `reason` |
| `1103` | `MANIFEST_SCHEMA_VIOLATION` | Missing required field, unknown property, wrong type, or pattern mismatch against `manifest.schema.json`. | `field`, `reason` |
| `1104` | `MANIFEST_UNSUPPORTED_VERSION` | `manifestVersion` is not `1`. | `version` |
| `1105` | `MANIFEST_INCOMPATIBLE_LIBRARY_VERSION` | Current library version does not satisfy `requiredLibraryVersion`. | `required`, `actual` |
| `1106` | `MANIFEST_INCOMPATIBLE_APP_VERSION` | Host app version does not satisfy `requiredAppVersion`. | `required`, `actual` |
| `1107` | `MANIFEST_INVALID_PERMISSION` | Function declares a permission not present in root `permissions`, or malformed permission identifier. | `function`, `permission` |
| `1108` | `INTEGRITY_HASH_MISMATCH` | Streamed SHA-256 digest or exact byte size does not match `manifest.json`. | `path`, `expected`, `actual` |
| `1109` | `INTEGRITY_MISSING_FILE` | File declared in `manifest.json` (`assets` or `functions`) is absent from the archive. | `path` |
| `1110` | `INTEGRITY_ORPHAN_FILE` | Archive contains an undeclared file (excluding reserved `manifest.json` and `manifest.sig`). | `path` |

## 1200–1299 — `signature` (Ed25519 Authenticity)

| Numeric | Code | Trigger | Key `details` Fields |
| --- | --- | --- | --- |
| `1201` | `SIGNATURE_MISSING` | Policy requires a signature (`pinned`, or `tofu` for an already-trusted extension), but `manifest.sig` is absent. | `policy`, `extensionId` |
| `1202` | `SIGNATURE_INVALID_FORMAT` | `manifest.sig` fails JSON parsing, schema validation, or base64 decoding to 32/64 bytes. | `reason` |
| `1203` | `SIGNATURE_INVALID` | Ed25519 cryptographic verification failed over the raw bytes of `manifest.json`. | `fingerprint` |
| `1204` | `SIGNATURE_KEY_NOT_TRUSTED` | Under `pinned`, signer public key is not in the host-configured trusted key set. | `fingerprint` |
| `1205` | `SIGNATURE_KEY_MISMATCH` | Under `tofu`, upgrade public key fingerprint differs from the key pinned on initial install. | `extensionId`, `expectedFingerprint`, `actualFingerprint` |

## 1300–1399 — `wasm` (Compilation, Execution, ABI & Permissions)

| Numeric | Code | Trigger | Key `details` Fields |
| --- | --- | --- | --- |
| `1301` | `WASM_INVALID_MODULE` | Module bytes fail WebAssembly validation or header check. | `function`, `reason` |
| `1302` | `WASM_MEMORY_LIMIT_EXCEEDED` | Module declares no `max` memory (Web), initial/max pages exceed limit, or `memory.grow` denied by `StoreLimits`. | `function`, `limitPages`, `actualPages?` |
| `1303` | `WASM_COMPILATION_FAILED` | Runtime failed to compile module bytes. | `function`, `reason` |
| `1304` | `WASM_INSTANTIATION_FAILED` | Instantiation failed (missing required export/import, start-function trap, or type mismatch). | `function`, `reason` |
| `1305` | `ABI_UNSUPPORTED_VERSION` | Exported `rnx_abi_version()` returned a value other than `1`. | `function`, `version` |
| `1306` | `ABI_MALFORMED_ENVELOPE` | Envelope header shorter than 8 bytes, bad version/kind/codec/flags, or length mismatch. | `reason` |
| `1307` | `ABI_ALLOC_FAILED` | Guest `rnx_alloc` returned `0` or out-of-bounds offset. | `function`, `requestedBytes` |
| `1308` | `ABI_PAYLOAD_TOO_LARGE` | Request or response payload exceeds `maxPayloadBytes`. | `limit`, `actual` |
| `1309` | `ABI_CODEC_ERROR` | Payload failed UTF-8, JSON, or MessagePack encoding/decoding. | `codec`, `reason` |
| `1310` | `WASM_OUT_OF_FUEL` | Execution exhausted configured fuel budget. | `function`, `fuelLimit` |
| `1311` | `WASM_TIMEOUT` | Execution exceeded `timeoutMs` (epoch interruption or Web Worker termination). | `function`, `timeoutMs` |
| `1312` | `PERMISSION_DENIED` | Function imported an unauthorized host function or `onPermissionCheck` denied a call. | `extensionId`, `function`, `permission` |
| `1313` | `WASM_TRAP` | Guest trapped during execution (unreachable, div-by-zero, OOB memory access, stack overflow). | `function`, `reason` |
| `1314` | `WASM_GUEST_ERROR` | Guest returned a `Response Error` envelope (`kind = 0x02`). | `function`, `guestCode?` |
| `1315` | `HOST_FUNCTION_ERROR` | Registered host function handler threw or rejected. | `hostFunction`, `reason` |

## 1400–1499 — `lifecycle` (Install, Upgrade, Storage & Cancellation)

| Numeric | Code | Trigger | Key `details` Fields |
| --- | --- | --- | --- |
| `1401` | `OPERATION_ABORTED` | Host callback invoked `abort()` or caller cancelled via `AbortSignal`. | `stage` |
| `1402` | `EXTENSION_ALREADY_INSTALLED` | Install requested for an `id` that already exists without upgrade semantics. | `extensionId`, `installedVersion` |
| `1403` | `EXTENSION_NOT_FOUND` | Requested extension `id` is not registered. | `extensionId` |
| `1404` | `EXTENSION_DISABLED` | Operation attempted on a disabled extension. | `extensionId` |
| `1405` | `EXTENSION_DOWNGRADE_REJECTED` | Upgrade package version is lower than the currently installed version while anti-downgrade is enabled. | `extensionId`, `installedVersion`, `candidateVersion` |
| `1406` | `EXTENSION_PERMISSION_UPGRADE_REJECTED` | Host rejected an upgrade requesting new permissions via `onPermissionChange`. | `extensionId`, `addedPermissions` |
| `1407` | `FUNCTION_NOT_FOUND` | Requested function name is not declared in the extension manifest. | `extensionId`, `function` |
| `1408` | `ASSET_NOT_FOUND` | Requested asset path is not declared in the extension manifest or missing on disk/OPFS. | `extensionId`, `path` |
| `1409` | `STORAGE_IO_ERROR` | Filesystem, OPFS, or IndexedDB read/write/rename failure. | `reason` |
| `1410` | `STORAGE_CORRUPTED` | Persisted extension state or `verifyOnLoad` check failed integrity verification. | `extensionId`, `path?`, `reason` |

## 1500–1599 — `repository` (Remote Catalog & Downloads)

| Numeric | Code | Trigger | Key `details` Fields |
| --- | --- | --- | --- |
| `1501` | `REPO_NOT_FOUND` | Referenced repository `id` is not registered. | `repositoryId` |
| `1502` | `REPO_TEMPLATE_ERROR` | URL template contains an unresolved or invalid placeholder. | `template`, `placeholder` |
| `1503` | `REPO_NETWORK_ERROR` | HTTP failure, DNS/TLS error, or request timeout fetching index or archive. | `url`, `status?`, `reason` |
| `1504` | `REPO_INVALID_INDEX` | Remote `repository.json` failed JSON parsing or `repository.schema.json` validation. | `repositoryId`, `reason` |
| `1505` | `REPO_DOWNLOAD_LIMIT_EXCEEDED` | Streamed download exceeded `maxZipSize` or declared release `size`. | `url`, `limit`, `actual` |
| `1506` | `REPO_PACKAGE_HASH_MISMATCH` | Downloaded archive SHA-256 did not match `release.sha256` from `repository.json`. | `extensionId`, `expected`, `actual` |

## 1600–1699 — `config` & Internal

| Numeric | Code | Trigger | Key `details` Fields |
| --- | --- | --- | --- |
| `1601` | `CONFIG_INVALID` | Invalid preset name, inconsistent limit relationship (e.g., `maxFileSize > maxTotalUncompressedSize`), or invalid host option. | `field`, `reason` |
| `1699` | `INTERNAL_ERROR` | Unexpected invariant violation inside runtime, FFI, or WASM adapter. | `reason` |
