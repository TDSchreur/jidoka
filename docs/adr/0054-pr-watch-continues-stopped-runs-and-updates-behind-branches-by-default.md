---
status: accepted
---

# `jidoka-pr-watch` continues stopped runs and updates behind branches by default

[`jidoka-pr-watch`](../../skills/jidoka-pr-watch/SKILL.md) mostly reported instead of acting. On a pull request a Jidoka run owns, review comments became Findings that nobody worked on, because continuing a stopped run was opt-in ([ADR-0046](0046-pr-watch-continues-stopped-runs-only-on-opt-in.md)). A behind branch was never updated: updating was opt-in ([ADR-0027](0027-pr-watch-merges-and-updates-branches-only-on-opt-in.md)) and was never done on a pull request an unfinished run owns.

We decided that two chores are on by default and the user turns them off in their own words ("don't continue runs", "don't update my branches"): continuing stopped runs that hold open review Findings, and updating behind branches. Merging and fixing CI stay opt-in. The first report states all four chores and which are on. The eligibility rules and the one-continuation-per-run record of ADR-0046 carry over unchanged into the skill's ["Continue a stopped run"](../../skills/jidoka-pr-watch/SKILL.md) section: a run is eligible with an open review Finding and an `agent_stopped` or `usage_limit` stop (or done, in a mode), never when its agent is `active`, compacting or `unknown`, a block holds it or its mode is `null`, and at most one agent is started per run for the same open Findings and verdict.

A behind branch on a pull request an unfinished run owns is also updated, when the run's agent is `stopped` (pause `agent_stopped`, `usage_limit` or `null`), the run's worktree is clean and the merge has no conflict. The watch merges the base in the run's own worktree, verifies and pushes without force. When the agent is `active`, compacting or `unknown`, the merge conflicts or the worktree is dirty, the branch is left to the run and reported.

This supersedes ADR-0046 and the update-branch default of ADR-0027; merging stays opt-in under ADR-0027.

## Considered Options

- **Keep both opt-in.** Rejected: for pull requests a run owns, the common case, the watch then only reports, and Findings sit unworked.
- **Turn fix CI and merge on too.** Rejected: merging is one-way, and a CI fix pushes code nobody reviewed.
- **Update behind branches with a rebase.** Rejected for the reasons in ADR-0027: it forces a push and rewrites reviewers' diffs.

## Consequences

- The watch spends tokens unattended by default. A user who does not want that says so when starting the watch.
- A behind branch on a stopped, unfinished run gets a merge commit in the run's worktree; the run verifies again at its Finish stage.
