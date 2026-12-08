## Finish

Open the pull request with `jidoka pr open` and watch CI with `jidoka pr wait`, as Pull request and CI below describes; do not call `gh` or `az` directly for that (for another host, follow that section).

Use `jidoka-pr` to write the pull request description, and give it the review record for its Review section, so reviewers see what was checked without the agent session.
From Check: take the Findings from `jidoka run inspect` (id, check, location, text, outcome, reason and fix commit), and give each check that ran, the commit it reviewed, its outcome and the Reworks it caused, and each skipped check with the reason. Findings recorded in Finish (`review`, `user`) go in the same list, and every Rework is given with its origin, destination and decision (`rework_history` in `jidoka run inspect <id> --json`).
In a workflow without Check, say that no review ran before the pull request.
Name every deferred Finding with its reason; a Finding the user chose to finish with is set to `deferred`, never left open.
Commit anything still uncommitted that belongs to the change as a new commit; a review follow-up is not such work (see Review follow-ups in Finish).
Verify the final commit before pushing: reuse the latest passing `verified` result when the final commit contains exactly the checked code and its relevant inputs are unchanged, otherwise run `jidoka run gate <id> verified` on it.
Report the result; do not open the pull request while a check fails or cannot run.
Then follow Pull request and CI, included below, to open the pull request and watch CI.
The Finish report tells the user to run `jidoka run cleanup <id>` once the pull request merges, and to start the next run in a fresh agent session (`/clear` in Claude Code, `/new` in Codex, `/clear` in Copilot CLI) so its context starts small.

If the pull request merges while CI is being checked, run `jidoka run sync <id>` to reconcile its state, then follow the reported cleanup instructions.

When `jidoka run next` prints a Change group, this run is one of several related changes. Its prerequisites are advisory: they never block Finish or the pull request. Report each outstanding prerequisite to the user with its status, and advise them to wait for those before merging. Tell the user that the pull request's link belongs in the group's shared spec, and that whoever confirms or reopens a milestone with `jidoka group confirm` or `jidoka group reopen` also updates its status in that spec. A prerequisite the run's pull request must wait on is described in the pull request, as Pull request and CI says.

### Review follow-ups in Finish

A review follow-up is a change the open pull request needs after Check: a pull request or human review comment, or a request from the user, including a late change to what the spec asks for. Never commit one outside a Rework, however small: the description says what Check covered, and a commit made in Finish would skip Build and Check. CI fixes and base updates (Pull request and CI) are not review follow-ups and are not Reworks. A comment that needs no change, such as a question or a point you decline with a reason, only needs a reply.

`jidoka-fast` has no Rework, so its Finish records no Findings. Commit nothing for a review follow-up there and finish the run as usual: report each comment or request that needs a change, and tell the user that this run cannot take it and that it needs a new run.

In `jidoka-full` and `jidoka-balanced`:

1. **Record** one Finding per follow-up: `jidoka run update <id> --finding review <file:line|-> "<what has to change>" --review-comment "<link>"` for a pull request review comment, where `<link>` (quoted, since an Azure DevOps link contains `&`) links to that one comment (GitHub: ending in `#discussion_r<id>`, `#issuecomment-<id>` or `#pullrequestreview-<id>`; Azure DevOps: the pull request URL with `?discussionId=<thread-id>&commentId=<comment-id>`). Leave out `--review-comment` for human review outside the pull request, and use `--finding user - "<what has to change>"` for a direct request from the user. Jidoka records each review comment once: for one that is already a Finding, also one a pull request watcher recorded, it records nothing and names that Finding. Skip other follow-ups that are already recorded; `jidoka run inspect <id>` lists the Findings. Recording works while the run is blocked.
2. **Close** each Finding you will not fix: `--finding-status <finding-id>=dismissed:<reason>` when it is not a real problem (reply to the comment with the reason), or `deferred:<reason>` when the user chooses to finish with it. `fixed` is refused in Finish, because fixes come from a Rework. Finish cannot end as done while a Finding is open.
3. **Classify** each open Finding: `wording` for fixes limited to comments, docs, docstrings, log messages or typos in internal names, `behavior` for anything users or callers see or rely on. Reworks from Check and from Finish share one count and decision rule: Rework 3 needs the user's decision when any Finding is `behavior`, and every Rework after it needs one. When a decision is needed, a direct request from the user for the change is that decision; otherwise block the run with `jidoka run block <id> --reason "<decision needed>"`, list the Findings and ask the user.
4. **Choose the destination.** Go back to Build, the default, when the spec still holds and only the code must change. Go back to Define with `--to define` when the follow-up changes what the spec asks for: a new, changed or dropped requirement or acceptance criterion. It needs at least one `behavior` Finding and the user's decision, whatever the Rework number, given as in step 3.
5. **Resume first** when the run is blocked, for example after a CI timeout or while it waited for a decision: `jidoka run resume <id> --source "<what let work resume>"`. A Rework needs a running run.
6. **Start the Rework** with `jidoka run rework <id> [--to define] --finding <finding-id>=<wording|behavior> ... [--decision "<user's decision>"]`, one `--finding` for each open Finding. It prints the next stage's instructions; follow them through Build and Check back to Finish. In Build, commit each fix and mark the Findings it resolves with `--finding-status <finding-id>=fixed`.
7. **Update the pull request** back in Finish; never open a new one or close the old one. Rewrite the description and run `jidoka pr open` with the pull request's current title: `--body-file` replaces the open pull request's description. Then watch CI again on the new head.
