## Tracker setup

Follow this only when the workflow says the tracker is needed: always in jidoka-full, and in the lighter workflows only when the run reads or publishes a spec or tickets in the tracker.
A clear, bounded request planned in the conversation does not need it; never block such a run on it.
When needed, check that `.jidoka/agents/issue-tracker.md` exists in the run's worktree. `.jidoka/` is never committed, so a new worktree lacks it.
If missing, copy the `.jidoka/agents/` directory into the worktree from the checkout where the run started (if distinct from the run worktree and it has one), otherwise from the main checkout identified by `git worktree list --porcelain` (the first worktree, if not bare).
The copy is git-ignored and stays out of the pull request; do not modify the source checkout.
If it is absent everywhere, or the main repository is bare and no setup source exists, mark the run blocked with `jidoka run block <id> --reason "Run /jidoka-setup first"`, tell the user to run `/jidoka-setup` once in the original checkout and then start the run again (the new worktree picks up its output; this run's worktree can be removed), and stop.
Do not guess a tracker.
