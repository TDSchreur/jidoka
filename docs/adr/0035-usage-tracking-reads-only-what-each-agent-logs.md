---
status: accepted
---

> Partly superseded by [ADR-0056](0056-codex-usage-limits-come-from-the-turns-error.md): Codex usage limits are read from the logged error, no longer inferred from a rate-limit snapshot. Also by [ADR-0060](0060-copilot-usage-limits-come-from-session-errors.md): Copilot usage limits are detected. The rest of this decision stands.

# Usage tracking reads only what each agent logs

Jidoka reads the local logs of Claude Code, Codex and Copilot CLI for token usage, cost and pauses. It does not guess what a log lacks: where an agent writes no signal, Jidoka shows the figure as unknown or the pause as undetected, so a gap is visible and a number is never invented.

## Consequences

These parity gaps are known and accepted:

- **Prices.** Codex does not say which cache retention a cache write used, so OpenAI models have no cache-write price, and some model IDs are unpriced (see `src/usage/cost.rs`). Such rows show an unknown or partial cost, never zero. Copilot rows on OpenAI models inherit this.
- **Copilot usage limits** are read from a `session.error` with `errorType` `quota` or `rate_limit`.
- **Codex usage limits** are read from the `usage_limit_exceeded` error on a turn's `task_complete`. Older Codex versions that do not log the error show no usage-limit pause.

## Considered options

- **Detect limits from idle gaps or time heuristics.** Rejected: it would label ordinary idle time as a usage limit.
- **A hard-coded guessed cache-write price for OpenAI models.** Rejected: a wrong number is worse than an unknown one.
- **Wait for agents to log more before shipping compaction parity.** Rejected: compaction is logged today, and the gaps above are recorded instead of blocking it.
