# Git Workflow and Commits

This repository follows **Conventional Commits 1.0.0** with strict emphasis on **short, clear, atomic commits** written in **English**.

## Format

```text
<type>(<scope>): <short imperative summary>
```

- **Language**: All commit messages (subject, body, and footers) MUST be written in **English**.
- For breaking changes, add `!` before `:` or include a `BREAKING CHANGE: <details>` footer.
- Keep the subject concise and direct (ideally <= 72 characters, no trailing period).
- Body is optional: include it only when the *why* is not obvious from the diff.

## Allowed Types

| Type | When to use |
| --- | --- |
| `feat` | New user-facing capability or feature |
| `fix` | Bug fix |
| `docs` | Documentation only (`AGENTS.md`, `agent_docs/`, `README.md`) |
| `refactor` | Code restructuring without behavior changes |
| `test` | Adding or fixing tests |
| `perf` | Measurable performance improvement |
| `build` | Cargo, pnpm, Gradle, Podspec, or build script changes |
| `ci` | Continuous integration workflows or config |
| `chore` | Minor maintenance not affecting production code or tests |
| `revert` | Reverts a previous commit |

## Monorepo Scopes

- `core` — `crates/rnx-core`
- `ffi` — `crates/rnx-ffi`
- `wasm` — `crates/rnx-wasm`
- `rn` — `packages/react-native-extended` (shared API and native iOS/Android layer)
- `web` — `react-native-web` adapter (OPFS, IndexedDB, Web Workers)
- `cli` — `packages/cli`
- `repo` — repository protocol and client
- `agent` — `AGENTS.md`, `agent_docs/` (memory, plans, protocols)
- `docs` — public project documentation
- `workspace` — root monorepo config (`.gitignore`, Cargo/pnpm workspace, linters)

## Granularity Rules (short commits)

1. **One logical unit per commit**: Ideally maps to 1 step (`PN.M`) or a small sub-step of the active plan.
2. **Do not bundle unrelated changes**: Keep refactors, features, large test suites, and unrelated doc updates in separate commits whenever practical.
3. **Every code commit must build** and pass the relevant checks for its crate/package.
4. **Prefer several small commits** over a single massive commit at the end of a phase.
5. **Never commit secrets, temporary binaries, or untracked build artifacts**.

## Examples

### Good
- `docs(agent): initialize AGENTS.md and agent_docs system`
- `build(workspace): scaffold Cargo and pnpm workspaces`
- `feat(core): add streaming zip entry size enforcement`
- `test(core): add zip bomb and zip slip fixture tests`
- `feat(web): implement OPFS file storage backend`
- `fix(wasm): reject modules exceeding configured max memory`

### Anti-patterns (avoid)
- `feat: implement phase 1` (too large, hides what changed)
- `chore: updates and fixes` (vague, lacks useful type/scope)
- `feat(core): add zip validator, update README, and refactor cli` (multiple unrelated units mixed)
