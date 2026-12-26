# Memory, Plans, and Handoff Protocol

Designed to maintain exact continuity across iterations, sessions, agents, and models. All entries in plans, memory files, ADRs, open questions, and worklogs MUST be written in **English**.

## Structure

- `agent_docs/memory/state.md` — Compact snapshot of current project state (always kept current).
- `agent_docs/memory/decisions.md` — ADRs (confirmed architectural decisions).
- `agent_docs/memory/open_questions.md` — Open questions (`open`) blocking steps, plus archive of resolved questions (`resolved`).
- `agent_docs/memory/worklog.md` — Concise chronological log of sessions and handoffs.
- `agent_docs/plans/README.md` — Master index of plans and reusable template for new plans.
- `agent_docs/plans/NNNN-<slug>.md` — Detailed phased plans with atomic steps (`P0.1`, `P1.2`, etc.).

## Mandatory Session Cycle (Start -> Execute -> Handoff)

### 1. Start (cold-start)
1. Read `agent_docs/memory/state.md`.
2. Open the active plan referenced in `state.md`.
3. Check `agent_docs/memory/open_questions.md`.
4. If the next step is linked to an `open` question, **stop and ask the user** before implementing.

### 2. Execution
1. Before editing code, mark the step as `[~]` (`in_progress`) in the plan and reflect it in `state.md`. Keep ideally only **1-2 steps** active at a time.
2. Execute small changes aligned to the current step (short, atomic commits per `agent_docs/git_workflow.md`).
3. Verify using the step's verification criteria. If a new question blocks progress:
   - Add `Q-NNN` to `open_questions.md` (status `open`, noting which step it blocks).
   - Mark the step as `[!]` (`blocked`).
   - Update `state.md` and ask the user.
4. Once completed and verified, mark the step `[x]` (`done`) and update the progress counter (`X/N steps`) in both the plan and `agent_docs/plans/README.md`.

### 3. Close / Handoff (mandatory when ending a session or switching agents/models)
1. Update `agent_docs/memory/state.md` with: active plan, current phase, `in_progress` steps, recommended next action, and open blockers.
2. Add a concise entry to `agent_docs/memory/worklog.md` (date, summary of work, verification run, commits or git state).
3. If a new architectural decision was confirmed, append it as the next `ADR-NNN` in `agent_docs/memory/decisions.md`.

## Standardized Statuses

| Mark | Status | Meaning |
| --- | --- | --- |
| `[ ]` | `pending` | Not started |
| `[~]` | `in_progress` | Currently executing |
| `[x]` | `done` | Completed and verified |
| `[!]` | `blocked` | Blocked by an open question (`Q-NNN`) or external dependency |
| `[-]` | `skipped` | Intentionally skipped (record reason) |

## Managing Open Questions (`open_questions.md`)

- Use sequential IDs (`Q-001`, `Q-002`, ...).
- Always include: `Status`, `Blocks` (e.g., `0001/P1.3`), `Context`, `Options`, and `Recommendation`.
- When the user resolves a question:
  1. Move it from **Open Questions** to **Resolved Questions** with the answer and date.
  2. If it establishes an architectural decision, add or update the corresponding ADR in `decisions.md`.
  3. Unblock the step in the plan (`[!]` -> `[ ]`) and update `state.md`.

## Adding Future Plans

1. Copy the template in `agent_docs/plans/README.md` to `agent_docs/plans/NNNN-<slug>.md` using the next sequential number (`0002-...`, `0003-...`).
2. Register the new plan in the index table in `agent_docs/plans/README.md`.
3. Never delete completed plans; mark them `done` to preserve historical traceability.
4. Update `Active plan` in `agent_docs/memory/state.md` when the new plan becomes active.
