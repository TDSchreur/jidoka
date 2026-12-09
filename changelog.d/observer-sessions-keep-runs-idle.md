## Fixed

- A pull request watch that hands review Findings to a stopped run no longer revives it. `jidoka run update` with only `review` Findings leaves agent activity alone and records neither the caller's `--session` nor `--agent-home`, and `run inspect` and such an update no longer claim a session for the run, so `run find` keeps reporting `stopped` ([ADR-0047](../docs/adr/0047-observer-commands-do-not-count-as-a-runs-agent.md), #753).
