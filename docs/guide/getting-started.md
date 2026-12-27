# Getting Started

`react-native-extended` lets your React Native app load third-party `.zip` extensions safely across **iOS**, **Android** (New Architecture), and **`react-native-web`**.

Each extension can ship:

- Verified static assets (images, themes, binary data) with SHA-256 integrity checks.
- Isolated WebAssembly functions (`.wasm`) that run without JIT on mobile (`wasmi`) and inside a Web Worker on Web.
- An optional Ed25519 signature (`manifest.sig`) authenticated before installation.

## Requirements

| Platform | Requirement |
| --- | --- |
| React Native | `>= 0.76.0` with **New Architecture** enabled |
| iOS | iOS `15.1+`, `RCT_NEW_ARCH_ENABLED=1` |
| Android | API level `24+`, `newArchEnabled=true` |
| Web | Modern browser with Web Workers, OPFS, and IndexedDB (no `COOP`/`COEP` headers required) |
| Node (tooling) | Node.js `>= 20` |

## 1. Install the Package

```bash
pnpm add react-native-extended
```

For authoring, packing, signing, and verifying extensions, install the CLI as a dev dependency:

```bash
pnpm add -D @react-native-extended/cli
```

## 2. Create a Platform Adapter and `ExtensionManager`

Use `NativeExtensionRuntime` on iOS/Android and `WebExtensionRuntime` on Web, then pass the adapter into the shared `ExtensionManager`.

```ts
// src/extensions.ts (iOS & Android)
import { Platform } from "react-native";
import {
  ExtensionManager,
  createNativeRuntimeAdapter,
  native,
} from "react-native-extended";

const runtime = new native.NativeExtensionRuntime({
  appVersion: "1.4.0",
});

export const extensions = new ExtensionManager({
  appVersion: "1.4.0",
  appId: "com.example.myapp",
  preset: "balanced",
  signaturePolicy: "tofu",
  adapter: createNativeRuntimeAdapter(
    runtime,
    Platform.OS === "ios" ? "ios" : "android",
  ),
  onPermissionCheck: async ({ extensionId, permission }) => {
    return permission !== "network.fetch" || extensionId.startsWith("com.example.");
  },
});
```

On `react-native-web`, swap the adapter (create `src/extensions.web.ts`):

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

const runtime = new WebExtensionRuntime({
  appVersion: "1.4.0",
  rnxWasmJsUrl,
  rnxWasmBinaryUrl,
  workerFactory: () => new Worker(workerUrl, { type: "module" }),
});

export const extensions = new ExtensionManager({
  appVersion: "1.4.0",
  appId: "com.example.myapp",
  preset: "balanced",
  signaturePolicy: "tofu",
  adapter: createWebRuntimeAdapter(runtime),
});
```

## 3. Install an Extension and Render an Asset

```tsx
import { useState } from "react";
import { Button, Image, Text, View } from "react-native";
import { extensions } from "./extensions";

export function ExtensionDemo() {
  const [status, setStatus] = useState("Idle");
  const [coverUri, setCoverUri] = useState<string | null>(null);

  const installAndRun = async () => {
    const installed = await extensions.installFromFile(
      "file:///path/to/demo-extension.zip",
      {
        onProgress: ({ processedEntries, totalEntries }) => {
          setStatus(`Validating ${processedEntries}/${totalEntries}...`);
        },
        onSuspicious: (warning, abort) => {
          if (warning.severity === "high") {
            abort();
          }
        },
      },
    );

    const uri = await extensions.getAssetUri(installed.id, "assets/cover.png");
    setCoverUri(uri);

    const result = await extensions.call<{ text: string }, { words: number }>(
      installed.id,
      "analyzeText",
      { text: "Hello from isolated WASM" },
      { codec: "json" },
    );

    setStatus(`Words: ${result.data.words}`);
  };

  return (
    <View style={{ gap: 12, padding: 20 }}>
      <Button title="Install & Run" onPress={installAndRun} />
      <Text>{status}</Text>
      {coverUri ? (
        <Image source={{ uri: coverUri }} style={{ width: 96, height: 96 }} />
      ) : null}
    </View>
  );
}
```

## Next Steps

- Configure native projects: [iOS & Android Setup](/guide/setup-ios-android)
- Configure bundlers for `react-native-web`: [Web Setup](/guide/setup-web)
- Handle upgrades, rollbacks, and permission diffs: [Installing & Lifecycle](/guide/installing-and-lifecycle)
- Build and sign your first `.zip` package: [Building Extensions](/guide/building-extensions)
