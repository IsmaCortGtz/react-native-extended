# Configuration Presets & Override Rules

Defines the 5 built-in presets, exact numeric defaults, override precedence, and validation invariants.

## Override Precedence

Configuration merges field-by-field from lowest to highest priority:

```text
preset defaults  <  global config  <  per-extension override  <  per-invocation override
```

Per-invocation overrides apply only to runtime options (`maxPayloadBytes`, `fuelLimit`, `timeoutMs`, `codec`).

## Preset Matrix

Byte sizes use binary units (`KiB = 1024`, `MiB = 1024 * 1024`). One WebAssembly linear-memory page equals `64 KiB` (`65_536` bytes).

### `ValidationLimits` (ZIP & Manifest)

| Field | `balanced` | `assetHeavy` | `dataIntensive` | `computeHeavy` | `strict` |
| --- | ---: | ---: | ---: | ---: | ---: |
| `maxZipSize` | `50 MiB` | `500 MiB` | `200 MiB` | `50 MiB` | `10 MiB` |
| `maxFileSize` | `20 MiB` | `250 MiB` | `150 MiB` | `16 MiB` | `2 MiB` |
| `maxTotalUncompressedSize` | `100 MiB` | `1024 MiB` | `500 MiB` | `100 MiB` | `20 MiB` |
| `maxEntries` | `512` | `2048` | `512` | `256` | `64` |
| `maxCompressionRatio` | `25.0` | `20.0` | `25.0` | `25.0` | `10.0` |
| `minBytesForRatioCheck` | `64 KiB` | `64 KiB` | `64 KiB` | `64 KiB` | `32 KiB` |
| `maxManifestSize` | `256 KiB` | `512 KiB` | `256 KiB` | `256 KiB` | `64 KiB` |
| `maxSignatureSize` | `4 KiB` | `4 KiB` | `4 KiB` | `4 KiB` | `4 KiB` |
| `maxPathLength` | `256` | `256` | `256` | `256` | `128` |

### `RuntimeLimits` (WASM Execution & Policies)

| Field | `balanced` | `assetHeavy` | `dataIntensive` | `computeHeavy` | `strict` |
| --- | ---: | ---: | ---: | ---: | ---: |
| `maxMemoryPages` | `256` (`16 MiB`) | `128` (`8 MiB`) | `2048` (`128 MiB`) | `1024` (`64 MiB`) | `64` (`4 MiB`) |
| `maxTableElements` | `1024` | `512` | `1024` | `4096` | `256` |
| `fuelLimit` | `10_000_000` | `2_000_000` | `50_000_000` | `200_000_000` | `1_000_000` |
| `timeoutMs` | `5_000` | `2_000` | `30_000` | `60_000` | `1_000` |
| `maxPayloadBytes` | `16 MiB` | `8 MiB` | `128 MiB` | `16 MiB` | `1 MiB` |
| `signaturePolicy` | `none` | `none` | `none` | `none` | `pinned` |
| `verifyOnLoad` | `wasm-only` | `wasm-only` | `wasm-only` | `wasm-only` | `all` |

> Note: `strict` sets `signaturePolicy: "pinned"`, which requires the host app to supply at least one trusted Ed25519 public key (otherwise configuration validation rejects with `CONFIG_INVALID`).

## Validation Invariants

Before running ZIP validation or WASM execution, merged configs **MUST** satisfy:

- `maxZipSize >= 22` (minimum valid empty ZIP archive EOCD length).
- `maxFileSize > 0` and `maxTotalUncompressedSize > 0`.
- `maxFileSize <= maxTotalUncompressedSize`.
- `maxEntries >= 1`.
- `maxCompressionRatio >= 1.0` and finite.
- `minBytesForRatioCheck >= 1`.
- `maxManifestSize >= 2` (minimum `{}`) and `maxManifestSize <= maxFileSize`.
- `maxSignatureSize >= 128` and `maxSignatureSize <= maxFileSize`.
- `maxPathLength >= 13` (must allow `"manifest.json"`).
- `maxMemoryPages >= 1` and `maxMemoryPages <= 65536` (4 GiB wasm32 ceiling).
- `maxTableElements >= 0`.
- `fuelLimit >= 1`.
- `timeoutMs >= 1`.
- `maxPayloadBytes >= 1`.

Violating any invariant returns `CONFIG_INVALID` (`1601`).
