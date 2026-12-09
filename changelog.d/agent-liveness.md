## Added

- `jidoka run find` and `jidoka run inspect` say whether an agent is working on a run: `agent` is `active`, `stopped`, `unknown` (the dashboard cannot tell, for example with usage collection off) or `none` (done), and `run find --json` also gives `blocking_reason`. The dashboard's run list and run detail carry `usage_collection` for it.
