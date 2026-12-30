## Pull request and CI

Jidoka's pull request commands need a signed-in tool for the host: `gh` for GitHub, `az` with the `azure-devops` extension for Azure Repos (`az login`, or a token in `AZURE_DEVOPS_EXT_PAT`), or `fj` (forgejo-cli) for Forgejo (`fj -H <host> auth login`, or `fj -H <host> auth add-key <username>` with an access token when `fj` does not support `login` for that host). They find the host from `origin`; `jidoka doctor` shows it and whether the tool and sign-in are there, and `jidoka pr host --json` names it (`provider` `github`, `azure` or `forgejo`). For any other or unconfigured host, open the pull request and watch every check until all complete (failures as well as success) with that host's own tooling, then record the URL with `--pr <url>`. `jidoka pr sync` needs only git, so it works on any host; the rest of this section applies with the host's tooling in place of `jidoka pr open` and `jidoka pr wait`. While waiting, keep `--activity "Waiting for CI"` set on the running run.

### Opening the pull request

Once the project's verification has passed on the final commit, push the branch and open a pull request against the base branch chosen in Workspace. Write the title and the description (in a file) first, following the repository's own pull request template when the base branch has one (`jidoka-pr` says where to look; fetch the base first, since the local branch may lack it), then run `jidoka pr open <run-id> --title "<title>" --body-file <path> --base <base>`. It checks that the worktree is clean and on the recorded branch, that the branch is not the base and has commits beyond it, and that the host's tool is signed in. Then it pushes the branch (never forced), opens the pull request or finds the one already open for the branch and replaces that one's description with the file, records its URL on the run and prints it (`--json` prints data). If it stops with a message, fix what it says and run it again: a retry never makes a second pull request.

### Forgejo

Forgejo support is basic: Jidoka opens the pull request and reads its state and head, nothing more. On Forgejo, `jidoka pr open` creates the pull request with `fj`; it does not find one opened by hand (`fj`'s own error, such as "already exists", is shown), and for a pull request the run already records it only pushes the branch and leaves the description as it was. There is no CI to wait for: after `jidoka pr open`, skip Watching CI and When CI fails, and leave Finish with `jidoka run advance` without `--skip-ci`; the CI gate skips itself with the reason "CI is not supported on Forgejo", as long as the pull request is open at the worktree HEAD. Keeping the branch current still applies before the push, with `jidoka pr sync` only (it needs only git). Report the pull request as ready for review, with the CI result "not supported on Forgejo".

### Pull requests in a change group

When `jidoka run next` prints a Change group, write its facts into the pull request description so a reviewer can check them later.
For each prerequisite, say what must happen first, naming repositories and pull requests as reviewers know them, not by run IDs, dependency IDs or local paths (for example the upstream change that must merge, or the version to publish or deploy).
Do not copy the status from `jidoka run next`; it goes stale.
When the spec is a web link, link it and say it holds the current status of each prerequisite and related pull request. When it is a local file, still describe the prerequisites but leave out its path and name, because reviewers cannot open it.
Omit the section for a run with no group or no prerequisites.
Jidoka does not check these prerequisites, so never say it has verified them.

### Watching CI

Run `jidoka pr wait <run-id>`. It follows the checks of the pull request's current head commit until all have ended, sets the activity of a running run to "Waiting for CI" itself, and prints one outcome with a matching exit status:

- `passed` (0): every check passed or was skipped.
- `failed` (2): a check failed. The output lists each failed check with its link, and the end of the failed log of up to three runs.
- `cancelled` (3): checks were cancelled and none failed.
- `timeout` (4): checks were still running at the end of `--timeout` (default 30 minutes).
- `head-changed` (5): the pull request got a new head commit while waiting, so the results say nothing about it; run the command again.
- `no-ci` (6): no check appeared within 90 seconds (or `--timeout` when shorter), so the project has no CI.
- `not-open` (7): the pull request was merged or closed. When it merged, the output lists the checks the host still had for the head and its first line says what they showed (all passed, some failed or were cancelled, or some still running); the run records that result only when every check had ended before the merge; with a check still running nothing is recorded, then or later.

Exit status 1 is a problem with the tools or the run (no `gh` or `az`, not signed in, no network, no pull request recorded); its message says what to do. It also says whether the branch is up to date, behind its base or in conflict. It never merges, pushes or updates the branch, and `passed` does not mark Finish done. On `not-open` it brings the run in line with the pull request, as `jidoka run sync <run-id>` does: a merged pull request clears the activity and marks Finish done, unless it merged during a Rework without the Rework's fixes, which blocks the run with a reason that says so; a closed one clears it and blocks the run with the reason "PR closed without merge". The dashboard does the same within about a minute, and its "Check PR" button at once. `--fail-fast` gives `failed` as soon as one check fails.

The command blocks until the checks end, so run it with a tool timeout longer than its `--timeout`, or in the background, and wait for its completion. Never restart or poll it: each restart or poll is a full-context request. A host tool that cuts commands off sooner (Claude Code's Bash tool stops at a host-imposed tool timeout; run it with `run_in_background` there, and with an async shell and its completion notification on Copilot CLI or a longer tool timeout on Codex) needs the background form.

### Keeping the branch current

A base branch that requires up-to-date branches refuses a stale pull request even when CI is green, and another pull request may land while yours is open. Check before you push, and again each time a CI watch ends or a check fails, with `jidoka pr sync <run-id> --base <base>`. It fetches the base, checks that the worktree is clean and on the recorded branch, and reports one outcome:

- `current` (0): the branch already contains the base.
- `pushed` (2): it merged the base with a normal merge commit, the base touched none of the change's own files, and it pushed the merge; watch CI again with `jidoka pr wait`.
- `needs-verification` (3): it merged the base cleanly, but the base touched files of the change, which it lists; run `jidoka run gate <run-id> verified` on the merged code, then push.
- `conflict` (4): the merge is left in progress with the conflicting files listed; resolve them, commit, run `jidoka run gate <run-id> verified` on the merged code and push.

Exit status 1 is a problem it explains, such as a dirty tree or a failed fetch. It also refuses (exit 1, nothing merged or pushed) when the pull request is already over: the run's stored state is merged or closed, or the branch has commits of its own and all of them are already in the base. For a merged pull request run `jidoka run cleanup <run-id>` instead. It never rebases, amends, force-pushes, resets or aborts, and never pushes your unpushed commits (it reports them and does not push the merge either). A renamed file counts as touched. If its own push of a clean merge failed, running it again pushes that merge; it never pushes a merge that needs verification or a conflict you resolved. A base update is neither a Rework nor a CI fix; `jidoka pr sync` notes it on the run. A conflict you cannot resolve with confidence blocks the run with that reason.

The base state that `jidoka pr wait` prints is a second view. On GitHub, `gh pr view --json mergeStateStatus` is a third: `BEHIND` means behind, `DIRTY` means it conflicts with the base, and `UNKNOWN` means GitHub is still working it out, so ask again rather than reading it as current. On Azure Repos and Forgejo, rely on `jidoka pr sync`.

Whenever you add to the branch, to resolve a conflict or fix CI, make a new commit and never rebase, amend or force-push: the review is pinned to a commit hash, and rewritten history would leave that pin and the reviewers' comments pointing at commits that no longer exist. A review follow-up is never added this way; it goes through a Rework, as Review follow-ups in Finish describes.

### When CI fails

On `failed`, read the failure details it printed (`jidoka pr wait --json` has them as data). When `jidoka run next` shows a CI repair model (the effective Build route), hand every repair to a fresh agent on that route, even when it is the coordinator's own model: the point is the agent's small, fresh context, because each repair request in the coordinator's long context re-reads all of it and triggers compactions. Give the agent the worktree, the failures, the spec or plan by path or URL (it reads it itself) and the workflow's build skill. It fixes the cause in a new commit on the same branch and reports back. As with Build tickets, you then run `jidoka run gate <run-id> verified` (the full verification, not just the failing check) or confirm it ran on exactly that commit, push, note it with a milestone update, and run `jidoka pr wait` again; repeat until CI is green. When no CI repair model is shown, do the repair yourself the same way. CI fixes are not Reworks. `jidoka pr open`, `jidoka pr wait` and `jidoka pr sync` always stay with you.

- Each failure says whether the same check also fails on the base branch (`base_result`: `failing`, `passing` or `unknown`). A failure that is `failing` and unrelated to the change is not yours to fix: do not investigate it or repair it, and do not block the run. When every remaining failure is such a failure, leave Finish with `jidoka run advance <run-id> --skip-ci --reason "<checks and the base evidence>"`, and say in the description and the report that CI is red because the base is red and the pull request is not ready. A mix of base and other failures keeps the normal CI gate. When the change is expected to fix that failure, repair it as above and say so in the description. A failure that is `passing` or `unknown` on the base is treated as caused by the change.
- After `head-changed`, run it again.
- For `cancelled` or `timeout`, look at the checks it lists; if the cause is not something you can fix, treat it as a failure you cannot fix.
- A failure you cannot fix (infrastructure problem, missing permission, flaky external dependency) blocks the run with that reason.
- On `no-ci`, skip the watch and say so.
- On `not-open`, report that the pull request was merged or closed and, when it merged, what its checks showed (name any that failed, were cancelled or were still running) and stop; the run has already followed it. When it says the pull request merged during a Rework, ask the user to choose: a follow-up pull request (resume the run with `jidoka run resume <run-id> --source "<the user's choice>"` and continue it; in Finish, `jidoka pr open` opens the new pull request from the branch), or discarding the run (`jidoka run cleanup <run-id> --discard` from the main checkout).

### Reporting the result

Never merge the pull request: merging is the human's review decision, and the run ends at a pull request ready for review. Report it as ready only when the outcome is `passed` (on Forgejo, which has no CI, once it is open) and the pull request is not behind its base. Keep the worktree for review follow-ups, which Review follow-ups in Finish describes. Report the link, the worktree path (after the merge, `jidoka run cleanup <id>` removes the worktree and local branch), the checks performed and the final CI result. If a required tool, permission or repository configuration is unavailable, report what remains, mark the run blocked with that reason, and stop.
