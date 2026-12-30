---
status: accepted
---

# `begin` blocks the run when it warns about the session

When the agent session is already recorded on another run, `jidoka run begin` tells the agent to stop and ask where to continue. It does not record that session on the new run, so the dashboard has no session log to watch and the run looked busy while it waited for the user. `begin` now blocks such a run itself, as `jidoka run block` does, and names the `jidoka run resume` command in the warning.

## Considered Options

- **Let the Workspace procedure tell the agent to run `jidoka run block`.** Rejected: `begin` already knows that an answer is needed, so an extra command for the agent costs a request and can be forgotten.
- **Record the warned session so that the dashboard notices the stop.** Rejected: the run would claim usage of a session that may never work on it.

## Consequences

- A caller that carries on after the warning must run `jidoka run resume <id> --source "<text>"` first; `jidoka run advance` refuses a blocked run. Unattended agents that share a session need this in their prompt.
- The dashboard never clears this block by itself, also not when the session becomes active again.
