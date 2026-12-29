---
status: accepted
---

# Codex usage limits come from the turn's error

Codex logs a turn that hits the usage limit as a `task_complete` with `error.codex_error_info` `usage_limit_exceeded`. Jidoka records the usage-limit pause from that error alone, replacing the inference from a `token_count` rate-limit window at 100% in [ADR-0035](0035-usage-tracking-reads-only-what-each-agent-logs.md), which also showed a pause for an account that keeps working on credits.

## Consequences

Older Codex versions that do not log the error show no usage-limit pause. Keeping the 100% inference as a fallback was rejected: it cannot tell a stopped account from one on credits.
