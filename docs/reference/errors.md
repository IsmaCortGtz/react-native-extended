# Error Handling

Every failure across Rust, FFI, WebAssembly, and TypeScript normalizes to `RnxError` with a stable `code`, `numericCode`, `category`, `message`, and structured `details`.

## Handling Errors in React Native

```ts
import { RnxError } from "react-native-extended";

try {
  await extensions.call("com.example.demo", "process", payload);
} catch (err) {
  if (!(err instanceof RnxError)) {
    throw err;
  }

  switch (err.code) {
    case "EXTENSION_DISABLED":
      // Prompt user to re-enable the extension
      break;
    case "PERMISSION_DENIED":
      // Ask user to grant err.details.permission
      break;
    case "WASM_TIMEOUT":
    case "WASM_OUT_OF_FUEL":
      // Show friendly message about execution budget
      break;
    case "STORAGE_CORRUPTED":
      // Offer to reinstall the extension
      break;
    default:
      console.warn(`[${err.category}:${err.numericCode}] ${err.code}: ${err.message}`);
  }
}
```

## Common Integration Errors

| Code | Numeric | Typical Cause & Fix |
| --- | --- | --- |
| `CONFIG_INVALID` | `1601` | Using `preset: "strict"` without `trustedPublicKeys`, or native TurboModule not linked (check New Arch enabled). |
| `EXTENSION_ALREADY_INSTALLED` | `1402` | Calling `installFromFile()` on an existing ID—use `upgradeFromFile()` instead. |
| `EXTENSION_DOWNGRADE_REJECTED` | `1405` | Candidate version is lower than installed version—pass `{ allowDowngrade: true }` only when intentional. |
| `EXTENSION_PERMISSION_UPGRADE_REJECTED` | `1406` | Upgrade requests new permissions and `onPermissionChange` was omitted or returned `false`. |
| `SIGNATURE_KEY_MISMATCH` | `1205` | `tofu` detected a different Ed25519 signer key on upgrade. |
| `WASM_MEMORY_LIMIT_EXCEEDED` | `1302` | On Web, the `.wasm` module lacks an explicit memory `max` or exceeds `maxMemoryPages`. |
| `STORAGE_CORRUPTED` | `1410` | Stored file failed `verifyOnLoad` SHA-256 check on disk. |

For the complete catalog of numeric codes (`1001`–`1699`), see [Error Catalog Specification](/spec/errors).
