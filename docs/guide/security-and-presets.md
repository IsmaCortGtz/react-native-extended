# Presets & Security

Every limit in `react-native-extended` is tuned through 5 built-in presets that match real React Native workloads.

## Built-In Presets

| Field | `balanced` | `assetHeavy` | `dataIntensive` | `computeHeavy` | `strict` |
| --- | ---: | ---: | ---: | ---: | ---: |
| `maxZipSize` | 50 MiB | 500 MiB | 200 MiB | 50 MiB | 10 MiB |
| `maxFileSize` | 20 MiB | 250 MiB | 150 MiB | 16 MiB | 2 MiB |
| `maxTotalUncompressedSize` | 100 MiB | 1024 MiB | 500 MiB | 100 MiB | 20 MiB |
| `maxEntries` | 512 | 2048 | 512 | 256 | 64 |
| `maxCompressionRatio` | `25.0` | `20.0` | `25.0` | `25.0` | `10.0` |
| `maxMemoryPages` | 256 (16 MiB) | 128 (8 MiB) | 2048 (128 MiB) | 1024 (64 MiB) | 64 (4 MiB) |
| `fuelLimit` | `10_000_000` | `2_000_000` | `50_000_000` | `200_000_000` | `1_000_000` |
| `timeoutMs` | 5 s | 2 s | 30 s | 60 s | 1 s |
| `maxPayloadBytes` | 16 MiB | 8 MiB | 128 MiB | 16 MiB | 1 MiB |
| `signaturePolicy` | `none` | `none` | `none` | `none` | `pinned` |
| `verifyOnLoad` | `wasm-only` | `wasm-only` | `wasm-only` | `wasm-only` | `all` |

::: tip Strict Preset Requirement
`strict` enables `signaturePolicy: "pinned"`, which requires at least one trusted Ed25519 public key via `trustedPublicKeys`. Missing or malformed keys throw `CONFIG_INVALID` (`1601`) immediately.
:::

## 4-Level Override Hierarchy

Settings merge field-by-field from lowest to highest priority:

```text
preset defaults  <  global config  <  per-extension override  <  per-invocation override
```

```ts
const extensions = new ExtensionManager({
  appVersion: "1.4.0",
  preset: "balanced",
  limits: {
    maxFileSize: 40 * 1024 * 1024, // global override
  },
  adapter,
});

// Give one trusted converter extension a higher binary ceiling
extensions.setExtensionOverride("com.example.video-converter", {
  preset: "dataIntensive",
  runtimeLimits: { timeoutMs: 45_000 },
});

// Override for a single call
await extensions.call("com.example.video-converter", "transcode", videoBytes, {
  codec: "raw",
  maxPayloadBytes: 256 * 1024 * 1024,
});
```

## Ed25519 Signature Policies (`manifest.sig`)

SHA-256 hashes detect corruption, while Ed25519 signatures authenticate who produced `manifest.json`.

| Policy | Behavior |
| --- | --- |
| `"none"` *(default)* | Signature is not required; ZIP limits and SHA-256 integrity checks still apply. |
| `"optional"` | Verifies `manifest.sig` if present (rejects invalid signatures) and reports `verified` or `unverified`. |
| `"pinned"` | Requires a valid signature from one of the base64 Ed25519 public keys in `trustedPublicKeys`. |
| `"tofu"` | Trusts the signer key on first install and requires the **exact same fingerprint** on future upgrades. |

```ts
// Pinned enterprise/first-party ecosystem
const strictManager = new ExtensionManager({
  appVersion: "1.4.0",
  preset: "strict",
  trustedPublicKeys: ["BASE64_32_BYTE_ED25519_PUBLIC_KEY="],
  adapter,
});
```

## Built-In Archive Defenses

Every `.zip` archive passes streaming validation before anything is installed:

- Real decompressed byte counting (never trusts spoofed headers).
- Anti-Zip-Slip path rejection (`..`, leading `/`, `\`, null bytes).
- Unix symlink and special-node rejection.
- Case-insensitive duplicate entry rejection.
- Local File Header vs. Central Directory cross-validation and overlap checks.
- Encrypted ZIP rejection and allowed compression methods (`Stored` / `Deflate` only).
- Zero orphan files and zero missing files relative to `manifest.json`.
