# AGENTS.md — react-native-extended

## WHAT

Cross-platform library for React Native (**iOS**, **Android** with New Architecture JSI/CxxTurboModule, and **`react-native-web`**) to install, validate, and execute `.zip` extensions containing:

- A validated `manifest.json` (author, version, SemVer compatibility for library and app, optional Ed25519 signature).
- SHA-256 verified assets (no orphans, no missing files) with streaming anti-zip-bomb limits.
- 100% isolated WASM functions (1 `.wasm` module per function): `wasmi` on iOS/Android; native WASM + JSPI inside a Web Worker (automatic fallback to resumable `wasmi`) **without `SharedArrayBuffer`**.

Planned monorepo layout (scaffolded in Phase 0):
- `crates/rnx-core` — Streaming ZIP validator, SHA-256, Ed25519, SemVer, and `wasmi` runtime.
- `crates/rnx-ffi` — C FFI layer for React Native New Architecture (iOS/Android).
- `crates/rnx-wasm` — `rnx-core` compiled to WASM for Web (exact validation parity + resumable fallback).
- `packages/react-native-extended` — Unified TS API, presets, repository client, and native/Web adapters.
- `packages/cli` — CLI to initialize, pack, sign, and verify extensions.

## WHY

Enable safe, easy-to-use, and profile-configurable third-party extension ecosystems (asset-heavy, high-volume `raw` binary data, or compute-heavy apps) while preserving strict isolation and security parity across platforms.

## HOW

Primary commands (always use **`pnpm`** for JS/TS):
- Rust: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- JS/TS: `pnpm format` (`oxfmt`), `pnpm lint` (`oxlint`), `pnpm typecheck`, `pnpm test`
- Full check: `pnpm check`

## Universal Rules

1. **Language (English only)**: ALL generated repository content — source code, comments, commit messages, documentation, and all AI/agent files (`AGENTS.md`, `agent_docs/*`) — MUST always be written in **English**, regardless of the language used in chat with the user.
2. **Formatting (CLI only)**: NEVER format code manually. Always run CLI formatters (`pnpm format` / `oxfmt` for JS/TS, `cargo fmt --all` for Rust) and linters (`oxlint`, `clippy`).
3. **Session start / handoff (mandatory)**:
   - On start or model/agent switch, read `agent_docs/memory/state.md`, the active plan, and `agent_docs/memory/open_questions.md`.
   - If the next step has `open` questions, stop and ask the user before implementing.
   - When advancing or closing a session, update the active plan, `agent_docs/memory/state.md`, and `agent_docs/memory/worklog.md`.
4. **Commits**: Follow **Conventional Commits** (`<type>(<scope>): <summary>`) in **English** with **short, atomic commits** (one logical unit per commit; avoid large bundled commits). See `agent_docs/git_workflow.md`.
5. **Confirmed decisions**: Respect all ADRs in `agent_docs/memory/decisions.md`. Do not revert accepted decisions without user approval.
6. **Hygiene**: Do not store large code snippets in `agent_docs/`; prefer pointers (`path:line`) to the authoritative source.

## Progressive Disclosure (`agent_docs/`)

Read only the document relevant to your current task:
- `agent_docs/memory/state.md` — **Always** on session start, close, or handoff.
- `agent_docs/plans/README.md` — Index of active/completed plans and template for new plans.
- `agent_docs/memory/open_questions.md` — Open questions and blockers to resolve before proceeding.
- `agent_docs/memory/decisions.md` — Confirmed ADRs (architecture, security, ABI, storage, language).
- `agent_docs/memory/worklog.md` — Concise handoff log across sessions and models.
- `agent_docs/planning_protocol.md` — Memory/plan system rules, step statuses, and handoff workflow.
- `agent_docs/architecture.md` — Architecture details, ZIP/WASM security, ABI, and repository protocol.
- `agent_docs/git_workflow.md` — Commit convention (Conventional Commits) and atomic granularity.
