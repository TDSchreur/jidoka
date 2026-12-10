---
status: accepted
---

# jidoka-fast takes a Rework from Finish back to Build

A review comment or user request on a Fast run's open pull request had no home: Fast refused Findings and Reworks, so the follow-up needed a new run that split one small change over two runs and two pull requests, or was committed outside the stage machine ([issue #771](https://github.com/TDSchreur/jidoka/issues/771)). We decided that `jidoka-fast` takes review follow-ups like `jidoka-full` and `jidoka-balanced`: Finish records `review` and `user` Findings, also on a done run under [ADR-0044](0044-a-rework-can-start-from-done-while-the-pull-request-is-open.md)'s conditions, and `jidoka run rework` starts from Finish. Because Fast has no Check, its Rework returns to Build only (`--to define` is refused), Build fixes the included Findings, passes `verified` and advances straight to Finish, and the Finish pass says in the pull request that no review ran on the follow-up. Fast shares the Rework count, cap and decision rule of [ADR-0006](0006-reworks-are-capped-and-the-user-decides-past-the-cap.md), and takes both `wording` and `behavior` Findings.

This supersedes the parts of ADR-0006 ("The Fast mode has no Check and no Reworks"), [ADR-0042](0042-a-rework-can-start-from-finish-and-return-to-define.md) and ADR-0044 that refused a Rework in Fast.

## Considered Options

- **Keep refusing, a new run for each follow-up.** Rejected: one small change gets two runs and two pull requests, and the second run starts with a fresh Define.
- **A Fast Rework through Check.** Rejected: Fast has no Check stage to return through; a follow-up that needs a review belongs in a new `jidoka-balanced` run.
- **Allow `--to define` in Fast.** Rejected: a spec change is the kind of change Fast is not meant for, and Fast's Define pass has no Rework guidance.
- **Only `wording` Findings in Fast.** Rejected: the line between wording and behavior is fuzzy, and Fast already ships behavior changes without review. The Finish guidance limits it instead: a follow-up that changes a public contract ([ADR-0050](0050-contract-changes-are-not-routed-to-fast.md)) or is bigger than the original change needs a new `jidoka-balanced` run, and Build's compatibility self-check still blocks an unapproved break.
- **A separate, smaller cap for Fast.** Rejected: one rule is simpler, and Rework 3 already brings the user in for a behavior fix.

## Consequences

- Fast's Build and Finish exits gain the `no-open-findings` gate, so a Fast Rework cannot return to Finish with a Finding still open, and Finish cannot end as done with one open. Outside a Rework a Fast run has no Findings, so the gate passes.
- `run next` gives a Fast Build after a Rework its own note (fix only the included Findings, mark them `fixed`, rerun the compatibility self-check, pass `verified`), a Fast Finish after a Rework a note that lists the Reworks and says no review ran, and its Rework move hint does not name `--to define`.
- [`jidoka-pr-watch`](../../skills/jidoka-pr-watch/SKILL.md) records review comments on a Fast run as Findings and can continue a done Fast run, as for Full and Balanced; only a run without a recorded mode still needs a new run for a follow-up.
