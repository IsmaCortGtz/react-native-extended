# Plans Index

Master registry of phased work plans. Never delete completed plans; mark them `done` to preserve historical traceability.

## Registered Plans

| ID | Plan | Status | Progress | Description |
| --- | --- | --- | --- | --- |
| `0001` | [Core Architecture & MVP](./0001-core-architecture-mvp.md) | `done` | `28/28` | Foundational plan for `react-native-extended` (Phases 0-5) |
| `0002` | [VitePress Docs, GitHub Pages & Publishing](./0002-docs-and-publishing.md) | `done` | `4/4` | English VitePress docs, GitHub Pages workflow, README refresh, npm/crates.io release prep |
| `0003` | [Native Readiness, Prebuilt Binaries & DX](./0003-native-readiness-and-dx.md) | `done` | `8/8` | P0/P1/P2 fixes for Android/iOS/RN 0.89+, prebuilt CI pipeline, safety, dual ESM/CJS |
| `0004` | [Streaming Native & OPFS Downloads](./0004-streaming-native-and-opfs-downloads.md) | `done` | `7/7` | Zero-HTTP/TLS-in-Rust streaming downloads via URLSession, HttpURLConnection, and Web OPFS |

---

## Creating a New Plan

1. Create `agent_docs/plans/NNNN-<slug>.md` using the next sequential ID (e.g., `0002-plugin-permissions-ui.md`).
2. Use the template below (all plan content must be in English).
3. Add a row to the table above and update `agent_docs/memory/state.md` when it becomes the active plan.

### Plan Template

```markdown
# Plan NNNN — <Title>

- **ID**: `NNNN`
- **Status**: `pending`
- **Progress**: `0/X steps`
- **Last updated**: `YYYY-MM-DD`
- **Related ADRs**: `ADR-XXX`
- **Open questions**: None

## Objective
<Brief 2-4 line summary>

## Phase 0 — <Name>
- [ ] `P0.1`: <Atomic, verifiable step>
  - **Verification criteria**: <How to confirm completion>
```
