# Full: Build

When Build is routed (see Model routing when supplied), hand each ticket, and a Rework's fixes, to a fresh agent on the build model as it describes; this takes precedence over the build skill's "do not require subagents".

Use `jidoka-implement` to implement the tickets on the run's feature branch. Use test-first development when allowed by project instructions; otherwise follow the project's test approach. Work sequentially in the run's worktree. Use targeted or quick checks during iteration, following the project's requirements; follow Verification in the shared procedures included below.

For each listed ticket, start work with `jidoka run update <id> --ticket-status <reference>=in-progress`. Commit the work so the worktree is clean, then run `jidoka run gate <id> tickets-verified` while the ticket is still in progress: Jidoka runs the project's ticket verification on that commit and records the result for that ticket attempt. On a failure, fix it, commit and run the gate again before marking the ticket `done`. When the work was declared unticketed, commit the Build candidate and run the same gate before leaving Build.

For a Rework, reopen only the listed tickets whose work the fixes revisit. Mark each affected ticket in progress and follow the same commit and verification steps for its new attempt. Unaffected tickets keep their evidence. For a fix-only Rework that leaves the listed tickets' work intact, keep their statuses and verify the reviewed candidate as directed in Check. If the run is unticketed, run `tickets-verified` on the Rework's Build candidate before advancing.
