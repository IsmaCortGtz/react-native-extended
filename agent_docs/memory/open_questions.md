# Open and Resolved Questions

Track pending questions that block plan steps, alongside the archive of answered questions.

## Open Questions (`open`)

No open blocking questions.

<!-- Template for new questions:
### Q-NNN: <Short title>
- **Status**: `open`
- **Blocks**: `<plan>/<step>` (e.g., `0001/P1.3`)
- **Context**: <What was found and why a decision is needed>
- **Options**:
  1. ...
  2. ...
- **Recommendation**: ...
-->

---

## Resolved Questions (`resolved`)

### Q-001: Async host functions on Web without `SharedArrayBuffer`
- **Resolved**: `2026-12-26` -> `ADR-003`
- **Decision**: `postMessage(callId)` RPC with `Transferable` + **JSPI** (`WebAssembly.Suspending`) and automatic fallback to resumable `wasmi` inside the Worker when JSPI is unavailable.

### Q-002: JS <-> WASM ABI for any language and large binary payloads
- **Resolved**: `2026-12-26` -> `ADR-004`
- **Decision**: Linear memory (`rnx_alloc`/`rnx_dealloc`) + 3 codecs (`raw`, `msgpack`, `json`).

### Q-003: Ed25519 cryptographic signing of `manifest.json`
- **Resolved**: `2026-12-26` -> `ADR-005`
- **Decision**: Support all 4 configurable policies (`none` default, `optional`, `pinned`, `tofu`).

### Q-004: ZIP validator parity on Web
- **Resolved**: `2026-12-26` -> `ADR-006`
- **Decision**: Compile the same Rust crate (`crates/rnx-core`) to WASM (`crates/rnx-wasm`) for Web.

### Q-005: Storage scope and React Native architecture
- **Resolved**: `2026-12-26` -> `ADR-007`
- **Decision**: New Architecture only; library-managed storage (sandbox FS on mobile; OPFS + ACID IndexedDB on Web).
