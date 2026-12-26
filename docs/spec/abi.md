# Host ↔ WASM ABI Specification (v1)

Normative specification for communication between the `react-native-extended` host runtime and isolated WebAssembly function modules. Implements `ADR-001`, `ADR-002`, `ADR-003`, and `ADR-004`.

## 1. Isolation Model

- **One `.wasm` module per function**: Each entry in `manifest.json#functions` maps to an independent `.wasm` file.
- **Immutable compiled module cache**: The runtime compiles and caches the immutable `Module` (or native `WebAssembly.Module` on Web).
- **Ephemeral execution state**: Every invocation creates a brand-new `Store` + `Instance` (mobile and Web fallback) or fresh `WebAssembly.Instance` (Web native path) and tears it down immediately after the call returns or traps. No global linear-memory state persists across calls.

## 2. Required Module Exports

Every `.wasm` module targeting ABI v1 **MUST** export:

| Export | Signature | Contract |
| --- | --- | --- |
| `memory` | `(memory)` | Linear memory. On Web, MUST declare an explicit maximum page count (`max`) less than or equal to the configured runtime memory limit. |
| `rnx_alloc` | `(size: u32) -> u32` | Allocates `size` bytes in linear memory (8-byte alignment recommended). Returns a non-zero offset on success, or `0` on out-of-memory or failure. When `size == 0`, the host does NOT call `rnx_alloc` and passes `(0, 0)`. |
| `rnx_dealloc` | `(ptr: u32, size: u32) -> ()` | Releases a buffer previously allocated by `rnx_alloc`. MUST be a safe no-op when `ptr == 0` or `size == 0`. |
| `rnx_invoke` | `(req_ptr: u32, req_len: u32) -> u64` | Single canonical entrypoint for the function. Reads the request envelope at `[req_ptr .. req_ptr + req_len]`, writes a response envelope into a freshly allocated buffer, and returns packed `(res_ptr, res_len)`. |

### Optional Export

| Export | Signature | Contract |
| --- | --- | --- |
| `rnx_abi_version` | `() -> u32` | Returns the ABI version implemented by the module. Defaults to `1` if omitted. If present and not equal to `1`, loading fails with `ABI_UNSUPPORTED_VERSION` (`1305`). |

### Packed Pointer-Length Return Value (`u64`)

Both `rnx_invoke` and host imports return a packed `(ptr, len)` pair encoded in a single `u64`:

```text
packed = ((ptr as u64) << 32) | (len as u64)
ptr    = (packed >> 32) as u32
len    = (packed & 0xFFFF_FFFF) as u32
```

If `packed == 0` (i.e., `ptr == 0` and `len == 0`) on return from `rnx_invoke`, the host treats the response as malformed (`ABI_MALFORMED_ENVELOPE`, `1306`).

## 3. Host Import ABI (WASM → Host)

Guest modules may call host functions registered via `ExtensionManager.registerHostFunction`.

- **Import module name**: `"rnx_host"`
- **Import field name**: Exact registered host function name (e.g., `"storage.getItem"`).
- **Signature**: `(req_ptr: u32, req_len: u32) -> u64`

### Security Enforcement

1. **Static linking (least privilege)**: Before instantiation, the host computes the module's effective permission set (its `permissions` field in `manifest.json`, or root `permissions` if omitted; empty if `[]`). Only host functions whose required permission is present in that set (or requires no permission) are linked into `"rnx_host"`. Any module importing an unauthorized host function fails at instantiation with `PERMISSION_DENIED` (`1312`) or `WASM_INSTANTIATION_FAILED` (`1304`) before a single instruction executes.
2. **Dynamic runtime guard**: Every invocation of a linked host import passes through the host's `onPermissionCheck` hook when configured. If denied (or rate-limited), the host does **not** run the handler and returns a `Response Error` envelope with `{ "code": "PERMISSION_DENIED", "message": "..." }`.

### Memory Ownership Rules

- **Host → Guest (`rnx_invoke`)**:
  1. Host validates the request payload size against `maxPayloadBytes`.
  2. Host encodes the full request envelope (`8 + payload_len` bytes).
  3. Host calls `rnx_alloc(envelope_len)` to obtain `req_ptr` (fails with `ABI_ALLOC_FAILED` if `0`).
  4. Host writes envelope bytes into `memory[req_ptr .. req_ptr + envelope_len]`.
  5. Host calls `rnx_invoke(req_ptr, envelope_len) -> packed`.
  6. Host calls `rnx_dealloc(req_ptr, envelope_len)` if the guest did not trap.
  7. Host validates `(res_ptr, res_len)` bounds and `payload_len <= maxPayloadBytes`, copies out the response envelope, and calls `rnx_dealloc(res_ptr, res_len)`.
- **Guest → Host (`rnx_host::<name>`)**:
  1. Guest allocates and writes the request envelope and calls the import `(req_ptr, req_len)`.
  2. Host validates bounds and `maxPayloadBytes`, executes the permission check and handler, and encodes the response envelope (`Response OK` or `Response Error`).
  3. Host calls guest `rnx_alloc(res_len) -> res_ptr`, writes the response envelope into guest linear memory, and returns `((res_ptr as u64) << 32) | (res_len as u64)`.
  4. Guest reads the response and frees it with `rnx_dealloc(res_ptr, res_len)`.

## 4. Async Bridging Across Platforms (No `SharedArrayBuffer`)

| Platform / Mode | Execution Mechanism |
| --- | --- |
| **iOS / Android (`wasmi`)** | Executes on a dedicated Rust background thread (never on the JS thread). Calls `wasmi` resumable execution so async host imports pause the WASM stack, await the JS `Promise`, and resume cleanly. |
| **Web with JSPI** | Runs native WebAssembly inside an isolated Web Worker. Async `"rnx_host"` imports are wrapped in `WebAssembly.Suspending` and bridged to the main thread via `postMessage(callId)` RPC with `Transferable` `ArrayBuffer` payloads. |
| **Web without JSPI (pure functions)** | Functions without async `"rnx_host"` imports always execute on native WebAssembly inside the Web Worker. |
| **Web without JSPI (async host calls)** | Functions declaring or importing async host functions transparently fall back to resumable `wasmi` compiled in `crates/rnx-wasm` inside the same Web Worker, communicating via the exact same `postMessage(callId)` RPC without `SharedArrayBuffer` or `COOP`/`COEP` headers. |

## 5. Binary Envelope Framing (Little-Endian, 8-Byte Header)

Every request and response buffer passed across the boundary uses an 8-byte little-endian header followed immediately by the payload bytes. Because the header is 8 bytes, the payload starts on an 8-byte aligned offset relative to the envelope start.

```text
Offset  Size  Field        Description
------  ----  -----------  -------------------------------------------------
0       1     version      Protocol version. Must be 0x01.
1       1     kind         0x00 = Request, 0x01 = Response OK, 0x02 = Response Error
2       1     codec        0x00 = raw, 0x01 = msgpack, 0x02 = json
3       1     flags        Reserved. Must be 0x00 in v1 (non-zero rejected).
4       4     payload_len  Unsigned 32-bit little-endian payload length in bytes.
8       N     payload      Payload bytes (N == payload_len).
```

### Header Invariants

- `total_len` **MUST** be at least `8`.
- `version` **MUST** equal `0x01`.
- `kind` **MUST** be `0x00`, `0x01`, or `0x02`.
- `codec` **MUST** be `0x00`, `0x01`, or `0x02`.
- `flags` **MUST** equal `0x00`.
- `8u64 + (payload_len as u64)` **MUST** equal `total_len as u64`.
- `payload_len` **MUST** be `<= maxPayloadBytes`.

### Codec Semantics

| Value | Name | Payload Format |
| --- | --- | --- |
| `0x00` | `raw` | Arbitrary binary bytes with zero serialization or base64 overhead. |
| `0x01` | `msgpack` | Binary MessagePack document (supports nested maps, arrays, and raw binary byte buffers). |
| `0x02` | `json` | Valid UTF-8 JSON document. |

If a function declares separate `inputCodec` and `outputCodec` in `manifest.json`, requests use `inputCodec` and responses use `outputCodec`; otherwise both default to `codec` (which defaults to `json`).

### Error Envelope Format (`kind = 0x02`)

- When `codec = 0x02` (`json`): payload is UTF-8 JSON:
  ```json
  {
    "code": "WASM_GUEST_ERROR",
    "message": "Human-readable error description",
    "details": {}
  }
  ```
  (`details` is optional.)
- When `codec = 0x00` (`raw`): payload is interpreted as a lossy UTF-8 error message and surfaced as `WASM_GUEST_ERROR` (`1314`).
- `codec = 0x01` (`msgpack`) error envelopes decode the same `{ code, message, details? }` map.

## 6. Bounds and Memory Safety Rules

Every host implementation (`rnx-core`, `rnx-ffi`, `rnx-wasm`, and the Web Worker native path) **MUST**:

1. Validate `ptr.checked_add(len)` against `u32::MAX` (no integer wraparound).
2. Validate `(ptr as usize + len as usize) <= memory.data_len()` before reading or writing any byte.
3. Reject `len < 8` or `payload_len > maxPayloadBytes` **before** copying payload bytes out of linear memory.
4. Enforce `StoreLimits` (linear memory and table caps), fuel metering, and timeout/epoch interruption (or `worker.terminate()` on Web).
5. Always release the ephemeral `Store`/`Instance` on completion, error, timeout, or trap.
