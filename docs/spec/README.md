# Formal Specifications (`docs/spec/`)

Authoritative contracts shared by `crates/rnx-core`, `crates/rnx-ffi`, `crates/rnx-wasm`, `packages/react-native-extended`, and `packages/cli`.

## Documents

| File | Purpose | Related ADRs |
| --- | --- | --- |
| [manifest.schema.json](./manifest.schema.json) | JSON Schema Draft 2020-12 for `manifest.json` | `ADR-002`, `ADR-004`, `ADR-008` |
| [manifest-sig.schema.json](./manifest-sig.schema.json) | JSON Schema Draft 2020-12 for optional `manifest.sig` | `ADR-005` |
| [repository.schema.json](./repository.schema.json) | JSON Schema Draft 2020-12 for remote `repository.json` | `ADR-008` |
| [abi.md](./abi.md) | Host ↔ WASM ABI v1 (`rnx_alloc`/`rnx_dealloc`/`rnx_invoke`, framing, codecs, async bridging) | `ADR-001`–`ADR-004` |
| [errors.md](./errors.md) | Typed error catalog (numeric codes, string codes, categories, wire format) | `ADR-006` |
| [presets.md](./presets.md) | Defaults, override precedence, and validation invariants for the 5 presets | `ADR-008` |

## Cross-Field Semantic Validation Rules (`manifest.json`)

JSON Schema validates shape and field patterns; validators (`rnx-core`) **MUST** additionally enforce:

1. **Reserved root entries**: Neither `assets` nor `functions` may declare `manifest.json` or `manifest.sig`. Both files are reserved by the validator (and `manifest.sig` is optional and excluded from orphan checks when present).
2. **Path uniqueness**: All `path` values across `assets` and `functions` combined must be unique.
3. **Function name uniqueness**: All `name` values in `functions` must be unique.
4. **Anti-Zip-Slip segment check**: Every path must contain only normalized non-empty UTF-8 segments, rejecting `.`, `..`, leading `/`, trailing `/`, `\`, and null bytes.
5. **Icon reference**: If `icon` is specified, it must exactly match an entry in `assets`.
6. **Least-privilege permission subset**: For every entry in `functions`:
   - If `permissions` is omitted, it inherits the extension's top-level `permissions`.
   - If `permissions` is explicitly `[]`, the function receives zero permissions.
   - If `permissions` is specified, every item must also appear in top-level `permissions` (`MANIFEST_INVALID_PERMISSION`).
7. **Exact archive parity**: Every declared asset and function must exist in the archive with matching uncompressed byte `size` and SHA-256 hex digest (`INTEGRITY_MISSING_FILE`, `INTEGRITY_HASH_MISMATCH`), and zero undeclared files may exist (`INTEGRITY_ORPHAN_FILE`).
8. **SemVer requirements**: Both `requiredLibraryVersion` and `requiredAppVersion` must parse cleanly as `semver::VersionReq` (e.g., `^0.1.0`, `>=0.1.0, <1.0.0`, `*`) and match the current library version and host app version respectively.

## Ed25519 Signature Policies (`manifest.sig`)

Signatures cover the **exact raw bytes** of `manifest.json` inside the archive. Key fingerprints are always computed by the validator as lowercase hex `SHA-256(raw_32_byte_public_key)`.

| Policy | Behavior |
| --- | --- |
| `none` (default) | Does not require `manifest.sig`; ignores it for trust decisions (if present, it is still bounded by `maxSignatureSize` and excluded from orphan checks). |
| `optional` | If `manifest.sig` is present, validates format and cryptographic signature (rejecting invalid signatures); reports `verified` or `unverified` to the host. |
| `pinned` | Requires a valid `manifest.sig` signed by a key present in the host-configured trusted key set. |
| `tofu` | On first install of an `id`, validates `manifest.sig` if present and records its key fingerprint in the local registry. On upgrades of the same `id`, if a key was previously recorded, requires a valid `manifest.sig` matching that exact fingerprint (`SIGNATURE_KEY_MISMATCH` otherwise). |

## Repository URL Template Expansion

Repository URLs may embed placeholders in `{{name}}` form:

- Built-in placeholders:
  - `{{app}}` — host app version (SemVer string).
  - `{{library}}` — `react-native-extended` version (SemVer string).
  - `{{platform}}` — `ios`, `android`, or `web`.
  - `{{appId}}` — host app identifier (e.g., `com.example.app`).
- Custom placeholders: resolved from caller-supplied key-value variables.
- Every substituted value **MUST** be RFC 3986 percent-encoded (safe for URL query parameters and path segments).
- Any remaining unresolved `{{...}}` placeholder fails immediately with `REPO_TEMPLATE_ERROR` (`1502`).
