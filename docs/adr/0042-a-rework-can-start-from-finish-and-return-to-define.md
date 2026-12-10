---
status: accepted
---

> Amended by [ADR-0044](0044-a-rework-can-start-from-done-while-the-pull-request-is-open.md): in `jidoka-full` and `jidoka-balanced` a Rework can also start from a done run whose pull request is still open.

> Partly superseded by [ADR-0053](0053-jidoka-fast-takes-a-rework-from-finish-back-to-build.md): `jidoka-fast` now also takes Findings in Finish and a Rework from Finish, back to Build only, so the "Allowing it in Fast too" rejection below no longer holds. The rest of this decision stands.

# A Rework can start from Finish and return to Define

A run in Finish could only move to done. When pull request review or a late spec clarification from the user meant the open pull request had to change, the agent could start a new run, which lost the run's history and split one change across two pull requests. It could also commit outside the stage machine, which left the pull request claiming a Check that the new commits never had ([issue #707](https://github.com/TDSchreur/jidoka/issues/707)). We decided that `jidoka run rework` can also start from Finish in `jidoka-full` and `jidoka-balanced`. With `--to define` it returns to Define instead of Build, from Check or from Finish, so the spec can be edited before Build. Finish records Findings under any check name, and two new names give the source: `review` for pull request or human review, and `user` for a direct request from the user. Each Rework records the stage it started from, the stage it went to, and `HEAD` at that moment. Records written before this change load as from Check to Build.

## Considered Options

- **A new run for each follow-up.** Rejected: it loses history, splits one change across runs and pull requests, and costs a fresh Define.
- **`advance --force` to an earlier stage.** Rejected: no Finding, classification or decision would be recorded.
- **Committing follow-ups in Finish as activity.** Rejected: the Review section would claim coverage the new commits never got.
- **Allowing it in Fast too.** Rejected: Fast has no Check, so a Rework would bring nothing back under review. Fast keeps refusing a Rework, as [ADR-0006](0006-reworks-are-capped-and-the-user-decides-past-the-cap.md) says.
- **A separate counter for Reworks from Finish.** Rejected: gate results are kept per Rework number, so a single counter makes earlier Check results go stale. The decision rule already brings the user in at the cap.

## Consequences

- Reworks from Finish count toward the cap of three, as in ADR-0006.
- `--to define` always needs at least one `behavior` Finding and `--decision`, whatever the Rework number, because a spec change is a behavior change.
- After a return to Define, the agent edits the existing spec and records the changes as new tickets. Tickets already done are not reopened, so they keep their verification evidence.
- In Finish, a Finding can also be closed as `dismissed` or `deferred` with a reason, and Finish cannot be left as done while a Finding is open.
- A blocked run still has to be resumed before a Rework. Recording Findings works while blocked.
- Back in Finish, the existing pull request is kept. `jidoka pr open --body-file` replaces its description, and the Review section lists every Check pass and every Rework with its origin.
- `jidoka-pr-watch` does not run a Rework unattended. When a run in Finish owns the branch, it records `review` Findings and hands the run back to the user.
