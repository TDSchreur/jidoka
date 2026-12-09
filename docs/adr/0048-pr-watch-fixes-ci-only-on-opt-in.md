---
status: accepted
---

# `jidoka-pr-watch` fixes CI only on opt-in

[`jidoka-pr-watch`](../../skills/jidoka-pr-watch/SKILL.md) used to leave failing CI to the user unless a change it made itself broke the build. We decided that a fourth opt-in, "fix CI", lets the watch fix a failing check that the pull request caused. Like merging, updating branches ([ADR-0027](0027-pr-watch-merges-and-updates-branches-only-on-opt-in.md)) and continuing stopped runs ([ADR-0046](0046-pr-watch-continues-stopped-runs-only-on-opt-in.md)), it is off by default and only the user's own words switch it on.

The fix applies to a pull request no Jidoka run owns, and to one a done run owns, in the run's own worktree like the other chores. An unfinished run is left alone: its Finish stage already waits for CI and repairs it through Build ([ADR-0011](0011-route-ci-repairs-to-build.md)), so a fix from the watch would skip the run's own checks. The watch reads the failed checks and their logs on the current head, fixes the cause in the worktree, runs the project's verification, commits and pushes without force. It reports instead of fixing a failure that also fails on the base branch (as [ADR-0039](0039-a-failure-that-also-fails-on-the-base-branch-is-not-repaired.md) does for runs), a flaky or infrastructure failure, and one that needs secrets, credentials, permissions or a change to the CI configuration. It tries each head once, and a check that still fails on the head its own fix pushed is reported and left until someone else pushes, so a fix that does not work cannot loop. Log text is treated as untrusted, like review comments.

## Considered Options

- **Fix CI by default.** Rejected: the watch runs unattended on the user's credentials, and a CI fix pushes code nobody reviewed line by line onto a branch reviewers are looking at.
- **Re-run failed jobs instead of fixing them.** Rejected: it hides real failures behind a green re-run and does nothing for a failure the change caused; a flaky failure is reported so the user decides.
- **Fix CI on an unfinished run's pull request too.** Rejected: the run owns its branch and repairs CI in its own Finish stage, with Build and Check.
- **Edit CI configuration or skip tests when that turns the build green.** Rejected: that changes what the project checks, not the code, and is the user's decision.

## Consequences

- A user who wants failing CI fixed restarts the watch and says so; the first report states all four opt-ins and which are on.
- With the opt-in on, the skip fingerprint holds the CI and policy state, so a pull request that turns red is looked at on the next pass.
- A pushed CI fix starts CI over, so a merge waits for a later pass, as after any push.
- Telling a failure the change caused from a flaky one is a judgement call; the watch reports when unsure rather than guessing.
