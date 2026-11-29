## Verification

Jidoka runs the project's verification for the `verified` and `tickets-verified` gates, at the points the stage instructions name; never record them with `pass` or `fail`. Commit so the worktree is clean, then run `jidoka run gate <id> verified` (or `tickets-verified`). It runs the command that `jidoka.toml` at the repository root configures on that commit, records pass or fail from its exit status, and on a failure prints the end of the log and its path. Fix the failure, commit and run the gate again. The gate takes as long as the verification, so give the command enough time (a long tool timeout, or run it in the background and wait) instead of starting it again.

During iteration, find the project's test instructions in its agent instructions, contributing docs or build files, and use targeted or quick checks appropriate to the change at the project's cadence, unless the project or user requires more. Reuse a passing result only while the checked code and relevant inputs are unchanged. A missing required tool or failing required check blocks the run: fix it or mark the run blocked, and never skip it.

When the configured command is out of date, because the gate cannot start it or its log shows that a script or target it names was renamed, moved or removed in the project (a tool missing from this machine is a blocker, as above), update `jidoka.toml` to the project's current verification in this run, commit it, and run the gate again; do not block for that, and mention the change in the stage summary.

When the gate refuses because `jidoka.toml` names no verification command, do not work around it: ask the user to add one (`jidoka-setup` offers to create it), or block the run with that reason when nobody can answer.
