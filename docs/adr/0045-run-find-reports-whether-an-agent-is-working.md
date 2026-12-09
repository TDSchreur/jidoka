---
status: accepted
---

# Run find reports whether an agent is working

`jidoka run find --pr <url>` printed only a run's id, title, stage, status and mode. A caller such as [`jidoka-pr-watch`](../../skills/jidoka-pr-watch/SKILL.md), which hands review comments to the run that owns a pull request, could not tell whether that run's agent will act on them. `running` is also what a run shows when the dashboard cannot read its agent's logs, and `blocked` mixes "the agent's session stopped" (a block the dashboard set from a pause in the log) with "the agent asked the user something or hit the Rework cap" (a block the agent set).

We decided that `run find` and `run inspect` report one derived field, `agent` (Agent liveness), in text and JSON, and that `run find --json` also gives `blocking_reason` (the stored reason, or `null`). It has four values, decided by one rule (`Run::agent_liveness`):

- `none`: the run is done; no agent works on a done run.
- `stopped`: the run is blocked. A block the dashboard set (automatic, from a pause) means the agent's session stopped; any other block waits for the user, and `blocking_reason` says why.
- `active`: the run is running and the dashboard is watching its agent's session logs, so a stop would have blocked it: usage collection is on, the run's stored usage is tracked or partial, and the run was updated within the seven days the dashboard watches runs for pauses.
- `unknown`: the run is running but none of that can be confirmed: usage collection is off (`jidoka dashboard --no-usage` or `JIDOKA_USAGE=off`), the run's usage is `not tracked` or not collected yet, or the run is past the watch window.

`unknown` exists so callers never treat an unconfirmed run as live: a caller that sees it reports that Jidoka cannot tell, instead of assuming an agent is working or that it stopped. The rule errs towards `unknown`: the dashboard still reads attention signals with usage collection off, but it is not counted as confirmation.

The CLI learns whether usage collection is on from the run list and run detail it already fetches: each run gains `usage_collection` (a boolean). A dashboard that does not send it reads as off, so a newer CLI never reports `active` against an older dashboard.

A blocked run's reason alone does not say who set the block, and a reason written by the agent can read like a pause's. So `run find` and `run inspect` also report `pause`: `usage_limit`, `compaction` or `agent_stopped` when the dashboard blocked the run for that pause (the block is automatic and its reason is that pause's), and `null` otherwise, also for a run that is not blocked. Callers read `pause` and never match `blocking_reason` text, which is display text that may change. A legacy blocked run without a recorded block source reads its pause from the reason, as the dashboard does.

## Considered Options

- **Let callers compare `agent_updated_at` or the run's events themselves.** Rejected: every caller would reimplement a rule that depends on the dashboard's internals (when it stamps activity, which blocks are automatic, when it watches a run), and would break when those change.
- **Treat any `running` status as live.** Rejected: it is wrong whenever the dashboard does not read the agent's logs, which is exactly when a stopped agent goes unnoticed.
- **Let callers match `blocking_reason` text to tell a stopped session from a decision.** Rejected: it ties every caller to wording the dashboard may change, and an agent can write the same words. The contract value `pause` replaces it.
- **Store the verdict on the run.** Rejected: it depends on the dashboard's settings and the time, so a stored value would go stale.

## Consequences

- `run find --json` gains `agent`, `blocking_reason` and `pause` after `mode`, and `run inspect --json` gains `agent` and `pause`; existing fields keep their order. Their text output shows the verdict.
- `GET /api/runs` and `GET /api/runs/<id>` gain `usage_collection`.
- A run that has been running for over seven days without an update reads as `unknown`, even when its agent works.
