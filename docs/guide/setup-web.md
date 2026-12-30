# Web Setup (`react-native-web`)

On Web, `react-native-extended` runs the **exact same Rust validator** compiled to WebAssembly (`react-native-extended/wasm`), persists files in **OPFS** with ACID **IndexedDB** transactions, and executes extensions inside an isolated **Web Worker pool**.

For large downloads, the Worker supports constant-RAM streaming via `fetch()` + `ReadableStream` writing chunks straight into OPFS (`FileSystemSyncAccessHandle`), while `rnx-wasm` exposes `validateExtensionZipFromReader` for random-access `Read + Seek` validation without buffering the entire archive in WASM linear memory.

No `SharedArrayBuffer`, `Cross-Origin-Opener-Policy`, or `Cross-Origin-Embedder-Policy` headers are required.

## 1. Create the Web Extension Manager

Use React Native's platform file extension (`extensions.web.ts`) so native builds keep `extensions.ts` and Web builds load `WebExtensionRuntime`:

```ts
// src/extensions.web.ts
import {
  ExtensionManager,
  createWebRuntimeAdapter,
} from "react-native-extended";
import { WebExtensionRuntime } from "react-native-extended/web";

const workerUrl = new URL("react-native-extended/worker", import.meta.url);
const rnxWasmJsUrl = new URL("react-native-extended/wasm", import.meta.url).href;
const rnxWasmBinaryUrl = new URL(
  "react-native-extended/wasm/rnx_wasm_bg.wasm",
  import.meta.url,
).href;

const webRuntime = new WebExtensionRuntime({
  appVersion: "1.4.0",
  dbName: "myapp-extensions",
  opfsRoot: "myapp-extensions",
  maxWorkers: 2,
  rnxWasmJsUrl,
  rnxWasmBinaryUrl,
  workerFactory: () => new Worker(workerUrl, { type: "module" }),
});

export const extensions = new ExtensionManager({
  appVersion: "1.4.0",
  appId: "com.example.myapp",
  preset: "balanced",
  adapter: createWebRuntimeAdapter(webRuntime),
});
```

## 2. Bundler Notes

### Vite

Vite supports `new URL(..., import.meta.url)` natively. Exclude `react-native-extended` from dependency pre-bundling if Vite rewrites the `.wasm` path:

```ts
// vite.config.ts
export default {
  optimizeDeps: {
    exclude: ["react-native-extended"],
  },
};
```

### Webpack 5

Webpack 5 resolves `new Worker(new URL("react-native-extended/worker", import.meta.url))` automatically. Ensure `.wasm` files are emitted as asset resources (`type: "asset/resource"`).

### Static Public Hosting

If your bundler cannot resolve package subpath URLs into workers, copy the `wasm` files from `node_modules/react-native-extended/wasm/` into your `public/rnx/` folder and pass explicit URLs (`/rnx/rnx_wasm.js`, `/rnx/rnx_wasm_bg.wasm`).

## 3. Clean Up Blob URLs on Unmount

On Web, `getAssetUri()` returns a managed `blob:` URL backed by OPFS. Revoke it when your component unmounts to avoid leaking memory:

```tsx
import { useEffect, useState } from "react";
import { Image } from "react-native";
import { extensions } from "./extensions";

export function ExtensionAvatar({ extensionId }: { extensionId: string }) {
  const [uri, setUri] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    let currentUri: string | null = null;

    extensions
      .getAssetUri(extensionId, "assets/avatar.png")
      .then((resolved) => {
        if (active) {
          currentUri = resolved;
          setUri(resolved);
        } else {
          extensions.revokeAssetUri(resolved);
        }
      });

    return () => {
      active = false;
      if (currentUri) {
        extensions.revokeAssetUri(currentUri);
      }
    };
  }, [extensionId]);

  return uri ? <Image source={{ uri }} style={{ width: 64, height: 64 }} /> : null;
}
```

Uninstalling an extension automatically revokes every `blob:` URL belonging to that extension.

## 4. JSPI and Automatic `wasmi` Fallback

- **Pure functions** (no async host calls): always execute on **native WebAssembly**.
- **Async host calls on JSPI-capable browsers** (e.g., Chromium): execute on **native WebAssembly** using `WebAssembly.Suspending` / `WebAssembly.promising`.
- **Async host calls without JSPI** (e.g., Safari): transparently fall back to the lazily loaded resumable **`wasmi`** engine inside the same Worker.

You do not need to write separate extensions or branch your app code.

## 5. Inspect Memory Limits Early

On Web, the runtime inspects every `.wasm` binary header before instantiation. Modules without a declared memory `max` or exceeding `maxMemoryPages` are rejected with `WASM_MEMORY_LIMIT_EXCEEDED` (`1302`).
