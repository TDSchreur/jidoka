## Changed

- `jidoka-pr-watch` now updates branches that are behind and continues stopped Jidoka runs that hold open review Findings by default; merging and fixing CI stay opt-in. Say "don't update my branches" or "don't continue runs" when starting the watch to turn a default off. The first report lists all four chores and which are on.
- `jidoka-pr-watch` also updates a behind branch on a pull request an unfinished run owns, in the run's own worktree, when the run's agent has stopped, its worktree is clean and the merge has no conflict. Otherwise it leaves the branch to the run and reports it. [ADR-0054](../docs/adr/0054-pr-watch-continues-stopped-runs-and-updates-behind-branches-by-default.md) supersedes ADR-0046.
