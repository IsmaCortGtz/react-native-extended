# Assets & WASM Functions

Once installed, extensions expose SHA-256 verified assets and isolated WebAssembly functions through one unified API.

## Rendering Verified Assets

Use `getAssetUri()` to pass images or media directly to React Native components:

```tsx
const uri = await extensions.getAssetUri("com.example.demo", "assets/cover.png");
return <Image source={{ uri }} style={{ width: 120, height: 120 }} />;
```

- On **iOS & Android**, `uri` is a sandboxed `file://` URI.
- On **Web**, `uri` is a managed `blob:` URL (call `extensions.revokeAssetUri(uri)` on unmount).

To read raw binary bytes instead of a URI:

```ts
const bytes: Uint8Array = await extensions.readAssetBytes(
  "com.example.demo",
  "assets/preset.bin",
);
```

## Choosing a Codec: `json`, `msgpack`, or `raw`

Every invocation uses ABI v1 with three configurable codecs:

| Codec | Best For | Overhead |
| --- | --- | --- |
| `json` *(default)* | Small/medium structured payloads, text, configs | UTF-8 JSON encode/decode |
| `msgpack` | Structured objects containing binary `Uint8Array` fields | Compact binary framing (no base64) |
| `raw` | High-volume binary data (images, audio, PDFs, files) | Zero serialization |

### Structured `json` Call

```ts
const summary = await extensions.call<{ text: string }, { words: number }>(
  "com.example.text-tools",
  "analyzeText",
  { text: "Fast and isolated WASM" },
  { codec: "json" },
);
console.log(summary.data.words);
```

### Structured `msgpack` Call (with Embedded Binary)

```ts
const tagged = await extensions.call(
  "com.example.media",
  "inspectFrame",
  { frameIndex: 4, bytes: rawFrame },
  { codec: "msgpack" },
);
```

### High-Throughput `raw` Binary Call

Pass `Uint8Array` directly with no base64 inflation or JSON parsing:

```ts
const converted = await extensions.call<Uint8Array, Uint8Array>(
  "com.example.converter",
  "convertAudio",
  audioBytes,
  {
    codec: "raw",
    maxPayloadBytes: 128 * 1024 * 1024,
    timeoutMs: 30_000,
    fuelLimit: 50_000_000,
  },
);
```

On Web, you can transfer a standalone `ArrayBuffer` zero-copy into the Worker using `transferPayloadBuffer`.

## Per-Call Overrides

Any invocation can tighten or widen runtime execution ceilings for that single call:

- `codec` — override the function's manifest default codec.
- `maxPayloadBytes` — cap input and output payload size.
- `fuelLimit` — cap executed WebAssembly instructions.
- `timeoutMs` — wall-clock deadline (`worker.terminate()` on Web, interruption on mobile).
- `verifyOnLoad` — override `"wasm-only"`, `"all"`, or `"none"`.
