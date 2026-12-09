## Added

- `jidoka run find --json` and `jidoka run inspect --json` report `pause`: `usage_limit`, `compaction` or `agent_stopped` when the dashboard blocked the run for that pause, `null` otherwise (also for a block the agent set with a similar reason). The text output shows it too. `jidoka-pr-watch` reads `pause` instead of matching `blocking_reason` text ([ADR-0045](../docs/adr/0045-run-find-reports-whether-an-agent-is-working.md)).
