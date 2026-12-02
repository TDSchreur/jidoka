---
status: accepted
---

# Usage tracking reads only what each agent logs

Jidoka reads the local logs of Claude Code, Codex and Copilot CLI for token usage, cost and pauses. It does not guess what a log lacks: where an agent writes no signal, Jidoka shows the figure as unknown or the pause as undetected, so a gap is visible and a number is never invented.

## Consequences

These parity gaps are known and accepted:

- **Prices.** Codex does not say which cache retention a cache write used, so OpenAI models have no cache-write price, and some model IDs are unpriced (see `src/usage/cost.rs`). Such rows show an unknown or partial cost, never zero. Copilot rows on OpenAI models inherit this.
- **Copilot usage limits** are not detected. No logged usage-limit event has been seen. Copilot shows compaction pauses only.
- **Codex usage limits** are inferred from a `token_count` rate-limit snapshot with a window at 100% or more, because Codex does not persist the limit error. For an account that keeps working past the limit (credits), this can show a short pause that clears at the next message.

## Considered options

- **Detect limits from idle gaps or time heuristics.** Rejected: it would label ordinary idle time as a usage limit.
- **A hard-coded guessed cache-write price for OpenAI models.** Rejected: a wrong number is worse than an unknown one.
- **Wait for agents to log more before shipping compaction parity.** Rejected: compaction is logged today, and the gaps above are recorded instead of blocking it.
