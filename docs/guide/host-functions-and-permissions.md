# Host Functions & Permissions

Extensions start with **zero access** to device APIs, network, or app storage. Your app decides exactly which capabilities to expose through a two-layer permission model.

## Layer 1: Static Least-Privilege Declarations

Extensions declare permissions in `manifest.json` at the root level and optionally per function:

```json
{
  "permissions": ["storage.read", "storage.write"],
  "functions": [
    {
      "name": "readSettings",
      "path": "wasm/read.wasm",
      "permissions": ["storage.read"]
    },
    {
      "name": "pureMath",
      "path": "wasm/math.wasm",
      "permissions": []
    }
  ]
}
```

- If `functions[].permissions` is omitted, the function inherits the extension's top-level `permissions`.
- If set to `[]`, the function receives zero host permissions.
- Any permission not present in top-level `permissions` fails validation with `MANIFEST_INVALID_PERMISSION` (`1107`).
- During linking, only authorized host functions are injected into the module's `"rnx_host"` imports.

## Layer 2: Registering Async Host Functions

Expose JavaScript/React Native APIs with `registerHostFunction`:

```ts
import AsyncStorage from "@react-native-async-storage/async-storage";
import { extensions } from "./extensions";

extensions.registerHostFunction("storage.getItem", {
  permission: "storage.read",
  codec: "json",
  isAsync: true,
  handler: async (key: unknown) => {
    const value = await AsyncStorage.getItem(String(key));
    return { value };
  },
});

extensions.registerHostFunction("storage.setItem", {
  permission: "storage.write",
  codec: "json",
  isAsync: true,
  handler: async (input: unknown) => {
    const { key, value } = input as { key: string; value: string };
    await AsyncStorage.setItem(key, value);
    return { ok: true };
  },
});
```

Host functions can return plain values or `Promise`s—the native worker thread (mobile) or JSPI / resumable `wasmi` loop (Web) keeps your UI thread completely unblocked.

If your handler throws, the error crosses back to the guest as a structured error envelope (or fails the call with `HOST_FUNCTION_ERROR`, `1315`).

## Dynamic Guard (`onPermissionCheck`)

Use `onPermissionCheck` for live revocation, user confirmation, or rate limiting at the exact moment a WASM function invokes a host API:

```ts
extensions.setPermissionChecker(
  async ({ extensionId, functionName, hostFunction, permission }) => {
    if (isExtensionRevoked(extensionId)) {
      return false;
    }
    if (permission === "network.fetch") {
      return hasUserConsent(extensionId, functionName);
    }
    return true;
  },
);
```

Returning `false` blocks the host handler before it executes and returns `PERMISSION_DENIED` (`1312`).
