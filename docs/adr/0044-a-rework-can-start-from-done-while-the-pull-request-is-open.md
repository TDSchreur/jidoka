---
status: accepted
---

# A Rework can start from done while the pull request is open

A review comment that arrived after a run was done, while its pull request was still open, had no home: a done run took no Findings and could not start a Rework, so the only path was a new run that split one change over two pull requests. We decided that in `jidoka-full` and `jidoka-balanced` a done run can take such a review follow-up. It accepts new `review` and `user` Findings, and `jidoka run rework` starts from it, when it was completed in Finish by CI, a skipped CI check or an override (not by a merge), its worktree was not cleaned up and a pull request is recorded. The Rework also reads the pull request's state live from the host when it is requested, before the run store is locked, and needs it open or a draft; a read failure refuses it with the host's message. The Rework sets the run back to `running` in the destination stage, clears `completion` and `finished_at`, and records the cleared `finished_at` as `done_at` on its Rework record, with `from: finish`. The earlier exit to done stays in `stage_exits`. All other Rework rules of [ADR-0042](0042-a-rework-can-start-from-finish-and-return-to-define.md) and [ADR-0006](0006-reworks-are-capped-and-the-user-decides-past-the-cap.md) are unchanged, including the shared count of three.

The time between done and that Rework is not the run's. A run is active from its first Timeline mark to `finished_at`, minus each span from a Rework's `done_at` to that Rework's start, and one `Run` method answers whether it was active at a moment. Token usage, the overlap of runs that contest a session, pauses, idle gaps and attention signals all use it; a done span is neither a pause nor an idle gap.

## Considered Options

- **A new run for the late comment.** Rejected: one change gets two runs and two pull requests, and the second run starts with a fresh Define.
- **Use the cached pull request state.** Rejected: it is read about once a minute in the background, so a merge just before the Rework would go unnoticed; the Rework reads it live instead.
- **Reopen the run in Finish and let the agent record the Rework there.** Rejected: it adds a state that is neither done nor a Rework, and the Rework already records where it started.
- **Count the done span as an idle gap.** Rejected: nobody was working on the run, so its usage and pauses would be wrong.
- **Allow it in `jidoka-fast`.** Rejected: Fast has no Rework ([ADR-0042](0042-a-rework-can-start-from-finish-and-return-to-define.md)).

## Consequences

- A done run's `status`, `completion` and `finished_at` are no longer final while its pull request is open: readers of done runs see it running again after such a Rework. [ADR-0019](0019-record-run-lifecycle-completion-and-stage-exit-evidence.md)'s completion evidence is cleared, and the earlier exit to done is the remaining record of it.
- A run done by a merge, discarded, cleaned up, without a pull request, or whose pull request is merged or closed, still needs a new run for a follow-up.
- A done run still takes `dismissed` and `deferred` outcomes; it never takes `open` or `fixed`.
- `jidoka run find --pr` also reports a done run that was not completed by a merge and kept its worktree, with the run's `mode`; an unfinished run for the same pull request wins. It does not read the cached pull request state, since its caller knows the pull request is open. `jidoka-pr-watch` records `review` Findings on a done `jidoka-full` or `jidoka-balanced` run as it does in Finish, and leaves the pull request of a done `jidoka-fast` run alone, reporting that the comment needs a new run. It no longer updates, rebases or merges the pull request of such a done run, even with its opt-ins on.
