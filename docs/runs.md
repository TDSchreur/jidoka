# Runs and the dashboard

How the dashboard shows your runs, and the `jidoka run` commands that agents and you use to record them. Run `jidoka --help` for the commands and their options.

## The dashboard

Run `jidoka dashboard` in a separate terminal and open the URL it prints (<http://127.0.0.1:4311>, or another port when 4311 is taken).

- The theme follows your system; the Theme control at the bottom (System, Light, Dark, Windows 95) overrides it and is remembered in your browser.
- The andon strip (what needs you) and active runs stay at the top while you scroll.
- After a server restart an open page reloads itself once no dialog or menu is open.
- One dashboard serves every Project. Starting a second prints the running one's URL (warning on a different build) and exits.
- `dashboard.json` in the data folder holds port, pid and build; `jidoka run` uses it to find the dashboard, and a stale file counts as no dashboard.
- `jidoka dashboard --port <port>` picks the port (an error when taken).

## Starting a run with its workspace

`jidoka run begin "<title>"` creates a run and its workspace (a git worktree on a new branch from the pull request base branch) in one command. It replaces `jidoka run start`, `git worktree add` and the `jidoka run update` that records them; `run start` still works.

```text
jidoka run begin "<title>" [--agent <codex|claude|copilot>] [--mode <full|balanced|fast|jidoka-full|jidoka-balanced|jidoka-fast>]
                  [--base <branch>] [--branch <name>] [--json]
jidoka run begin --run <run-id> [--base <branch>] [--branch <name>] [--mode ...] [--agent ...] [--json]
```

- **Base.** `--base`, else the branch `origin/HEAD` points to; it is fetched and the worktree is made from `origin/<base>` (the recorded base commit). Agents pass the project's documented base.
- **Names.** `--branch` as given, else a kebab-case title (40 characters at most, `-2`, `-3`, ... until free). The worktree is `<repo-parent>/<repo-name>.worktrees/<branch, / replaced by ->`. An explicit name that exists stops the command.
- **Recorded.** Mode, worktree, branch, base commit, repository, session, stage define. It prints the run ID, workspace details and the Define instructions (as `jidoka run next <id>`). `--json` adds `exclude_added`, `exclude_warning`, `session_warning`, `session_runs` (the other runs on the session, each with `id`, `title`, `stage`, `status` and `finished`) and `next`.
- **One session per run.** When the current session is already recorded on another run, the output has a `Warning:` line naming that run and the fresh-session command (`session_warning`; `session_runs` in `--json` lists them), prints no instructions and does not record the session. The run is blocked until `jidoka run resume <id> --source <text>` (if the block cannot be recorded, the warning says to run `jidoka run block`; [ADR-0063](adr/0063-begin-blocks-the-run-when-it-warns-about-the-session.md)). When that run is unfinished, the warning adds that usage in the session cannot be split between runs, so the new run's tokens will not be tracked, and advises finishing or cleaning up that run first. The workflow skills then ask the user. The session comes from `CLAUDE_CODE_SESSION_ID`, `CODEX_SESSION_ID`, `CODEX_THREAD_ID` or `COPILOT_AGENT_SESSION_ID`.
- **Ignored folders.** `.jidoka/` and `.scratch/` are added to `.git/info/exclude` (a failure only warns).
- **Failures.** Once the run exists, a missing `origin`, unknown base, failed fetch, unwritable git or taken name blocks the run with the reason and the retry command, and exits 1. Outside a repository, in a submodule or with a bad option no run is created. Nothing is ever deleted or reset.
- **Retry.** `jidoka run begin --run <id>` resumes: it takes over an existing branch or worktree only when given that branch, completes a missing worktree or record when clean, and otherwise stops and says what it found. A finished run or one with a workspace is refused.

## Reporting runs manually

`jidoka run start "Task title"` prints a run ID (`--agent claude|codex|copilot` is needed for model routing when the policy covers several agents), and `jidoka run update <id>` reports progress. Stages: `define`, `build`, `check`, `finish`. Statuses: `running`, `blocked`, `done`.

### Run context

A run records the context a new session needs to continue it: references and short summaries, never transcripts or secrets.

| Option | Records |
| --- | --- |
| `jidoka run start` | The canonical `repository` (main checkout) and the folder the run started in. |
| `--worktree <absolute-path>`, `--branch <name>`, `--base-commit <sha>` | Where the work lives and the commit it started from. |
| `--mode <full\|balanced\|fast\|jidoka-full\|jidoka-balanced\|jidoka-fast>` | The workflow mode (once; the same mode again is allowed). |
| `--spec <http(s)-url\|path>`, `--pr <http(s)-url>` | Spec and pull request. URLs with credentials, query strings or fragments are refused because they can carry secrets; only a spec may link one comment, as `<issue URL>#issuecomment-<number>` (GitHub, GitHub Enterprise, Forgejo) or `<work item URL>#<number>` (Azure Boards). |
| `--ticket "<reference> <title>"` (repeat), `--ticket-status <reference>=<pending\|in-progress\|done>` | The ordered ticket list, given whole each time (statuses of kept tickets are preserved), and progress. At most one ticket is in progress. |
| `--unticketed`, `--clear-tickets` | Declare work without tickets, or remove the plan. Listing tickets replaces an unticketed plan. |
| `--run-report <skill\|activity> "<text>"` (repeat) | A short report on the run, with the current stage and server time. |
| `--ticket-report "<reference>" <skill\|activity> "<text>"` (repeat) | The same for a listed ticket. |
| `--finding <check> <location\|-> "<text>"` (repeat) | An open [Finding](../GLOSSARY.md) from a check (a name `run next` lists, such as `code-review` or `compatibility`, `security`, `review` for pull request or human review, or `user` for a direct request from the user), in Check, in Build during a Rework, or in Finish (also while blocked), in every mode ([ADR-0053](adr/0053-jidoka-fast-takes-a-rework-from-finish-back-to-build.md)). A done run takes only `review` and `user` Findings, while its pull request can still take a Rework from done ([ADR-0044](adr/0044-a-rework-can-start-from-done-while-the-pull-request-is-open.md)); otherwise it refuses them. Ids F1, F2, ... per run; the reviewed commit (HEAD) and time are captured. |
| `--review-comment <link>` | Right after a `--finding review ...`: the pull request comment that Finding came from ([ADR-0043](adr/0043-a-finding-records-its-review-comment.md)). Accepted links: a GitHub pull request URL ending in `#discussion_r<id>` (review thread comment), `#issuecomment-<id>` (conversation comment) or `#pullrequestreview-<id>` (review body), or an Azure DevOps pull request URL ending in `?discussionId=<thread-id>&commentId=<comment-id>`. A Forgejo review comment is refused: replying to and resolving review comments is not supported on Forgejo yet ([ADR-0055](adr/0055-forgejo-is-a-pull-request-host-with-basic-support-through-fj.md)). The link must be on the run's recorded pull request. Jidoka compares links the way `run find` compares pull requests, so another spelling of the same comment counts as the same: a Finding whose comment is already on the run is not recorded, and `run update` names the Finding that has it without failing the rest of the update. The run record shows it as `review_comment: {url, replied_at, answered_at, answer_error}`: the last three record whether `jidoka pr open` replied to the comment, answered it (replied and resolved) or failed, after the Finding was fixed ([Pull requests and CI](pull-requests.md)). `run inspect` and the dashboard show the link. |
| `--finding-status <id>=<open\|fixed\|dismissed\|deferred>[:<reason>]` (repeat) | A Finding's outcome. `dismissed` and `deferred` need a reason, the others refuse one; `fixed` records HEAD as the fix commit. In Build during a Rework only `fixed` is allowed; in Finish `fixed` is refused, because fixes come from a Rework. A done run refuses `open`, but still takes `dismissed` and `deferred`. |
| `--summary <stage>=<text>` | A short summary per stage, kept after later stages begin. |
| `--agent-home <agent>=<absolute-path>` | The agent's home folder where [token usage](usage-tracking.md#token-usage) is read; commands that record a session record its home themselves. |

Limits: activity, block reasons, resume sources and Rework decisions are nonblank, at most 2,000 bytes; Finding text, location and reports at most 500 bytes (100 per update, 1,000 per run); a ticket reference at most 4,096 bytes without spaces. Omitted options keep their value; each has a `--clear-*` form. An inconsistent update is refused.

The mode adds the workflow skill, and the running dashboard adds each skill the agent's session logs show per stage (name and time only; skills used while another run was active in the same session are left out).

### Commands

```sh
jidoka run update <id> --activity "Implementing ticket #42" --ticket-status "https://github.com/owner/repo/issues/42=in-progress"
jidoka run update <id> --ticket-report "https://github.com/owner/repo/issues/42" activity "Tests passed"
jidoka run block <id> --reason "Waiting for credentials"
jidoka run resume <id> --source "User supplied credentials"
jidoka run update <id> --finding code-review src/main.rs:42 "Unchecked index panics on empty input"
jidoka run update <id> --finding review src/main.rs:42 "Rename the flag" --review-comment "https://github.com/owner/repo/pull/7#discussion_r123"
jidoka run rework <id> --finding F1=behavior --finding F2=wording
jidoka run rework <id> --to define --finding F3=behavior --decision "User asked to support the second case"
jidoka run advance <id> --summary finish="<what was completed>"
```

| Command | Does |
| --- | --- |
| `run next <id> [--json]` | Prints the current stage, instructions, open gates, allowed moves (next stage, and a Rework from Check or Finish while a Finding is open), summaries, tickets and the stage's routed model and effort. A done run with a recorded mode whose pull request can still take review follow-ups gets the Finish instructions and its Rework move, with a note that says so. In Check it also lists applicable and skipped checks (selection needs a readable diff from the base commit to HEAD) with their instructions, gates and routes. |
| `run gate <id> <gate> <pass\|fail> [--evidence "<text>"]` | Records a gate result for the current stage and Rework; a later result replaces an earlier one. |
| `run compat <id>` | Runs the project's contract-diff command against the base commit for the compatibility Review and records the outcome ([Compatibility command](#compatibility-command)). |
| `run advance <id>` | Checks the gates and moves on, or marks Finish done. Each option can be given once; record summaries for other stages with `run update`, which accepts several. Prints `Advanced run <id>` and the next stage's instructions (`--json`: the `run next --json` object). |
| `run block`, `run resume`, `run rework` | See below. |
| `run inspect <id> [--json]` | Prints context, Findings with their source (the check name, such as `from review`), Reworks, model routing and events. Each Rework shows its number, origin (`check` or `finish`), destination (`build` or `define`), the `head` it started at, classification, included Findings and decision; one saved before origin and destination were stored shows as from `check` to `build`, without a head. It also prints `Agent` with the run's agent verdict, as `run find` describes. `--json` also carries `agent` and `pause` (the same values as `run find`, next to the stored run fields; the text shows `Pause` when set), `ci_outcomes` (the CI verdicts `pr wait` and the CI gate saw: time, stage, head, outcome; [ADR-0038](adr/0038-the-run-record-keeps-a-capped-list-of-ci-outcomes.md)) and `routing_verdicts`. |
| `run find --pr <url> [--json]` | Prints the run that recorded this pull request URL with `--pr` or `pr open` and still owns it: its id, stage, status, mode, agent verdict and title, and the blocking reason when it is blocked. That is an unfinished run, or a done run completed by CI, a skipped CI check or an override (not by a merge) whose worktree was not cleaned up, since such a run can take a late review comment ([ADR-0044](adr/0044-a-rework-can-start-from-done-while-the-pull-request-is-open.md)). The pull request's cached state is not read: the caller knows whether it is open. An unfinished run wins over a done one; otherwise the most recently updated one is shown. GitHub and Azure Repos URLs match regardless of letter case, a trailing slash, percent escapes, a query or a page of the pull request such as `/files`, and a legacy `<org>.visualstudio.com` URL matches its `dev.azure.com/<org>` form. Finding none prints `No run owns this pull request.` and still exits successfully; `--json` prints `{"found": true, "id": …, "title": …, "stage": …, "status": …, "mode": …, "agent": …, "blocking_reason": …, "pause": …}` (`mode` is `null` when the run recorded none, `blocking_reason` when the run is not blocked) or `{"found": false}`. `agent` says whether an agent is working on the run ([ADR-0045](adr/0045-run-find-reports-whether-an-agent-is-working.md)): `none` for a done run (no agent works on it); `stopped` for a blocked run, where a block the dashboard set from a pause in the agent's log (such as "Agent stopped; it may need you") means the agent's session stopped and any other block waits for the user; `active` for a running run whose agent's session logs the dashboard reads, so a stop would have blocked it (usage collection is on, the run's usage is tracked or partial, and the run was updated within the seven days the dashboard watches it for pauses); `unknown` for a running run where the dashboard cannot tell (usage collection is off with `jidoka dashboard --no-usage` or `JIDOKA_USAGE=off`, the run's usage is `not tracked` or not collected yet, or the run is no longer watched). `unknown` is never treated as working or stopped. `pause` says why the dashboard blocked the run: `usage_limit`, `compaction` (the agent goes on by itself) or `agent_stopped` (the session stopped); it is `null` for a run that is not blocked and for a block the agent or a person set, even when its reason reads like a pause's, so a caller reads `pause` and does not match `blocking_reason` text. A legacy blocked run without a block source reads its pause from the reason. The dashboard's run list and run detail carry `usage_collection` (whether it collects usage) for this verdict; an older dashboard without it reads as off. [`jidoka-pr-watch`](../skills/jidoka-pr-watch/SKILL.md) uses it to hand review comments to the run that owns a pull request. |
| `run stats`, `run requests` | See [Token usage and request analysis](usage-tracking.md). |
| `run check`, `run sync`, `run cleanup` | See below. |

#### Gates

- `verified` and `tickets-verified` take no `pass` or `fail`: Jidoka runs the project's verification itself ([Verification command](#verification-command)). Fast requires `verified` in Build; Balanced and Full in Check on the final candidate and current Rework. It must match HEAD.
- Build needs a ticket plan in every mode. List all tickets or use `--unticketed`, and mark listed tickets active one at a time with `--ticket-status <reference>=in-progress`. Unticketed Full Build verifies HEAD for each Build pass, including Rework.
- In Full Build, commit the active ticket's work and run `jidoka run gate <id> tickets-verified` before setting `--ticket-status <reference>=done`. The CLI and API refuse the whole update unless each newly completed ticket has a latest passing result with a commit for its current attempt. If the refused update first listed the ticket, include the full updated `--ticket` list when setting `--ticket-status <reference>=in-progress`. Commit the work, run `tickets-verified`, then retry the completion update. `run advance` also checks that the verified commits are in the Build candidate's history.
- Reopening or re-listing a ticket needs a fresh pass. A Rework keeps passes for unaffected tickets. If an older run already lists an unverified ticket as done, start it again with `--ticket-status <reference>=in-progress`, run `tickets-verified` on committed work, then mark it done. Reporting other progress or restating an existing done status still works.
- In Check, record `checks-recorded` per applicable check (`--check <name>`) and `no-actionable-findings`, which is refused while any Finding is open (the error names the ids). An open Finding blocks Check even after a recorded pass.
- In Finish, `no-open-findings` refuses done while a Finding is open. Its message names the open Findings; start a Rework or close each as `dismissed` or `deferred` with `--finding-status`. Fast's Build has the gate too, so a Fast Rework cannot return to Finish before each of its Findings is `fixed`.
- Ticket completion, the Finish summary, open Findings in Finish and CI are checked automatically.

#### Advancing

- A failed gate leaves the run unchanged and prints the fix command; repeat `--summary` and `--activity` when retrying. A stage changes only through `run advance` or a Rework.
- `--force --reason "<text>"` skips unmet gates and records "Forced advance from <stage>: <text>" as a run report. 
- `--skip-ci --reason "<text>"` skips only the CI result in Finish. Use it when CI cannot be read, or when every remaining failure also fails on the base branch and is unrelated to the change ([ADR-0039](adr/0039-a-failure-that-also-fails-on-the-base-branch-is-not-repaired.md)). The pull request is still read once: it must be open and its head must match the worktree, and when it cannot be read only `--force` leaves Finish. It records `ci-skipped` with commit and reason, marks the CI gate bypassed and adds "Skipped CI check on <commit>: <text>" as a run report ([ADR-0026](adr/0026-skip-ci-skips-only-the-ci-gate.md)); not combinable with `--force`. A run whose pull request is on Forgejo needs no `--skip-ci`: leaving Finish skips the CI result by itself, recorded the same way with the reason "CI is not supported on Forgejo" ([ADR-0055](adr/0055-forgejo-is-a-pull-request-host-with-basic-support-through-fj.md)).
- Finish completion needs a Finish summary, no open Finding and an open pull request whose head matches the worktree and whose CI passed or has no checks (GitHub or Azure DevOps; with no checks it waits through a 90-second discovery period). On Forgejo the CI result is skipped by itself, as `--skip-ci` above says.
- `POST /api/runs/<id>/ci-outcome` takes `{head, outcome}`; the run adds stage and time ([ADR-0038](adr/0038-the-run-record-keeps-a-capped-list-of-ci-outcomes.md)).
- `POST /api/runs/<id>/advance` accepts `summaries`, `activity`, `sessions`, `agent_homes`, and `force` or `skip_ci` (not together) with a `reason`.
- Stage exits (Rework, outcome, gate evidence, forced reasons) show on the dashboard and in `run next`. A Rework exit reads like `Started Rework 2 from finish to define (F3=behavior)`; one saved without a destination went to Build.

#### Block, resume and Rework

`run rework` needs a running run in Check or Finish, and exactly one `--finding <id>=<wording|behavior>` for every open Finding; a blocked run must be resumed first ([ADR-0042](adr/0042-a-rework-can-start-from-finish-and-return-to-define.md)). Fast has no Check, so its Rework starts from Finish and returns to Build only; `--to define` is refused, and Build advances straight back to Finish, so no review runs on the fixes ([ADR-0053](adr/0053-jidoka-fast-takes-a-rework-from-finish-back-to-build.md)). A done run can also start one for a review follow-up: it must have been completed in Finish by CI, a skipped CI check or an override (not by a merge), keep its worktree and have a pull request recorded, which `run rework` reads live from the host and needs open or a draft; a read failure refuses it with the host's message ([ADR-0044](adr/0044-a-rework-can-start-from-done-while-the-pull-request-is-open.md)). Under the same conditions, the done run takes new `review` and `user` Findings first. The server assigns the next [Rework](../GLOSSARY.md) number, shared by Reworks from Check and from Finish, and tags the open Findings with it. It is `behavior` when any Finding is. A `behavior` Rework 3 and every Rework 4 or later need the user's authorization with `--decision`; a wording-only Rework 3 does not ([ADR-0006](adr/0006-reworks-are-capped-and-the-user-decides-past-the-cap.md)). A request that misses, repeats or names a non-open Finding is rejected. On success it prints the instructions of the stage the Rework went to.

`--to <build|define>`, given at most once, says where the Rework goes; it defaults to `build`. `--to define` returns the run to Define with its spec and tickets kept, so the spec can change before Build and Check run again. It needs at least one `behavior` Finding and `--decision`, whatever the Rework number. In that Define pass, `run next` says to edit the existing spec, add the changes as new tickets and list the whole plan again, and not to recreate the spec or tickets or reopen tickets already done; they keep their verification evidence. Define's exit to Build keeps the Rework number, and that Build implements the new tickets. In Full, the guidance on reopening listed tickets appears only in a Build pass entered straight from a Rework.

Each entry in `rework_history` records `from` (`check` or `finish`), `to` (`build` or `define`) and `head`, the worktree's `HEAD` when the Rework started. Entries saved before these fields existed read as from `check` to `build`, with no `head`. A Rework from done also records `done_at`, the `finished_at` it cleared when it set the run running again with no `completion`; the earlier exit to done stays in `stage_exits`, and the time from `done_at` to the Rework is left out of the run's Token usage, pauses and idle gaps. Gate results are kept per Rework, so back in Build and Check, ticket verification, `checks-recorded`, `no-actionable-findings` and `verified` need fresh results. Leaving Finish for a Rework clears the CI activity and keeps the recorded pull request; the next Finish checks `ci-passed` on the new head. In that next Finish pass, `run next` says to update the open pull request with `jidoka pr open --body-file`, which replaces its description ([Pull requests and CI](pull-requests.md)), instead of opening a new one, and to list every Check pass and every Rework with its origin, destination and decision in the description's Review section. In Fast, which has no Check, it says to list the Reworks and to state that no review ran on the follow-up.

### Continuing a run

Ask the agent to continue the run by ID. The workflow skills check the recorded repository, worktree, branch, base commit and Git state, report any difference and never reset, clean or discard work to match.

`jidoka run check <run-id> [--json]` compares the record with the repository. It only reads, but repository clean and process filters can run during `git status`, so use it only on repositories you trust.

Each of five checks reports `matches`, `differs` or `unknown` (never recorded, or removed by cleanup); one that needs a missing or differing worktree is `not-checked`.

| Check | Matches when |
| --- | --- |
| `repository` | The recorded repository exists and has the same `git rev-parse --git-common-dir` as the worktree. |
| `worktree` | It exists and `git worktree list --porcelain` lists it. |
| `branch` | `git branch --show-current` is the recorded branch (detached differs). |
| `base-commit` | A commit id (4 to 64 hex digits) the repository has, and an ancestor of HEAD. |
| `working-tree` | `git status --porcelain` is empty; otherwise the paths are listed. |

Unpushed commits are listed but are no difference. Exit status: 0 when nothing differs (unknown included), 2 when a check differs, 1 for a problem.

When Build has a pending listed ticket and no ticket in progress, `run check` advises marking the relevant ticket in progress if Git reports uncommitted changes. This message appears in the optional `advisory` field in JSON and leaves the consistency result and exit status unchanged. It relies on the current worktree status when you call `run check` and cannot detect work between commands or from commits already made.

`jidoka run sync <run-id> [--json]` reads the run's pull request state (`gh` for GitHub, `az` for Azure Repos, `fj` for Forgejo): merged completes a run in Finish (keeping its summary or recording "Pull request merged") and clears the activity; closed blocks with "PR closed without merge"; open changes nothing, as does an unreachable host. The dashboard does this for every run with a pull request, as does `jidoka pr wait`.

A merge during a Rework does not complete the run ([ADR-0044](adr/0044-a-rework-can-start-from-done-while-the-pull-request-is-open.md)). When the run is running or blocked in Define, Build or Check with a Rework under way, or back in Finish after a Rework from Finish (or done) while its worktree `HEAD` is neither the merged head nor one of its ancestors, the merge blocks the run (source `pull-request`) with "Pull request merged during Rework <n>; its fixes are not in it. Choose a follow-up pull request or discard the run." and records `merged_during_rework: {url, rework}`. A merged head the worktree does not have is fetched from origin first; when that fails in Finish, the reason instead says "Pull request merged after Rework <n>, but its merged head <commit> could not be fetched from origin, so it is unknown whether the fixes are in it. Check that commit, then choose a follow-up pull request or discard the run." For that comparison, after a Rework from Finish the merged head is read in the same host call as the state. A merge of that URL never completes the run, also not later in Finish, and `run advance` keeps refusing it. For a follow-up pull request, resume the run (`jidoka run resume <run-id> --source <text>`) and continue it: in Finish, `jidoka pr open` treats the merged pull request as not recorded, opens (or adopts an open) pull request from the branch and records its URL, whose merge completes the run as usual. To drop the work, use `jidoka run cleanup <run-id> --discard`. `run inspect` shows such a pull request as `Merged early` while the run still records it.

### Cleanup

`jidoka run cleanup <run-id> [--discard [--force]]` removes the worktree and local branch after the pull request merged. Run it from the main checkout. A directory git does not list as a worktree is left alone and named.

It reads the pull request state fresh and refuses (exit 1, nothing removed) unless it is merged, and also when the run records no pull request, the recorded pull request merged during a Rework without its fixes (`merged_during_rework`; use `--discard`), the pull request is from another branch, a worktree is recorded without a branch, the worktree is detached, on another branch, locked, dirty or contains your current directory, the local branch is not at the merged head commit or is checked out in another worktree, or a recorded path is relative.

Otherwise it runs `git worktree remove` (no `--force`), then deletes the branch with `git update-ref -d` pinned to the checked commit (squash merges work; a moved branch is kept). The worktree goes with everything in it (gitignored files such as `.env` too); the remote branch stays. The run stays on the dashboard with worktree and branch cleared, the activity "Cleaned up worktree and branch" and a `workspace_removed` marker that `run inspect` shows as `removed by run cleanup` (`jidoka run update --worktree` clears it; older runs read `unknown (not recorded)`; [ADR-0036](adr/0036-a-cleaned-up-run-keeps-a-workspace-removed-marker.md)). 

`--discard` removes the workspace of a run whose pull request did not merge ([ADR-0024](adr/0024-run-cleanup-discard-removes-unmerged-work-only-on-request.md)). It refuses while the pull request is open or a draft, and, listing them, when there are uncommitted changes or unpushed commits; `--force` (needs `--discard`) overrides those two. The other refusals stay. The run moves to Completed with "Workspace discarded".

### API and run records

- `POST /api/runs/<id>` accepts metadata such as `activity`, `tickets`, `ticket_status`, `sessions` and `agent_homes` (absolute paths keyed by `claude`, `codex` or `copilot`). `"unticketed": true` declares unticketed work, `"tickets": null` clears the plan. Omit a field to keep it, send `null` to clear a clearable one. Unknown fields, including the old `status`, `blocking_reason`, `rework` and `current_ticket`, are rejected. 
- `POST /api/runs/<id>/lifecycle` takes one object per request and returns the run:

  ```json
  {"action":"block","reason":"Waiting for credentials"}
  {"action":"resume","source":"User supplied credentials"}
  {"action":"rework","findings":[{"id":"F1","classification":"behavior"},{"id":"F2","classification":"wording"}],"decision":"User approved the behavior fix"}
  ```

- Server-owned fields: `updated_at`, `completion`, `rework`, `block_source`, `rework_history`, `merged_during_rework` and `pr_status` (Open, Draft, Merged or Closed; read about once a minute until merged with `gh`, `az` and its `azure-devops` extension, or `fj`; unknown without the tool or sign-in). `GET /api/runs[/<id>]` also returns the derived `needs_you`, and `usage_collection` (whether this dashboard collects usage), which `run find` and `run inspect` use for their `agent` verdict.
- `DELETE /api/runs/<id>` needs the page's session token (`X-Session-Token`) and removes only the record.

### What the dashboard shows

- **Needs you** covers blocked runs that may need attention; they come first, count in the page title and drive the andon strip and opt-in browser notifications. Automatic context compaction stays blocked, with its reason, until agent activity resumes.
- The detail is a route card along Define, Build, Check and Finish plus a Model routing table (requested next to actual usage, "Mismatch" when they differ), with the run's facts beside it from 1280 px. A local spec or ticket gets a View link and opens in the Reader, a dialog that renders the Markdown.
- It lists every pass through a stage (Reworks included) with start, duration and starting activity. A Check or Finish pass that led to a Rework is marked sent back, with the Findings that Rework included; the pass's other Findings, such as dismissed or deferred ones, are listed apart with their outcomes; a Define pass after a Rework to Define carries its Rework number; each Finding shows its source, such as `from review`. Reports show in the last pass of their stage (tickets' under their ticket); blocks and resumes show as "Blocked: <reason>" or "Resumed" (`run inspect`: "Events"). Pauses from the agent's log ([Pauses and requests for attention](usage-tracking.md#pauses-and-requests-for-attention)) and idle gaps appear the same way. Reports are agent-reported and may be incomplete; never include secrets or transcripts.

### Tokens and access

`POST /api/runs` and `POST /api/runs/<id>` need the CLI token in `X-Jidoka-Token`; the page's session token is refused, so reading the page grants no write access. A wrong token gets 401, a refused Host, Origin or content type 403.

- A new token is written on each dashboard start to `session-token` next to `runs.json`; the CLI reads it per request and says to (re)start `jidoka dashboard` when it is missing or refused. It never appears in an error or response.
- On Linux the file is mode 0600 and the folder 0700 when the dashboard creates or owns it (a symlinked folder is left as is); if it cannot be made private the dashboard fails to start. On Windows the file relies on the per-user rules of `%LOCALAPPDATA%`.

### Verification command

A project names its verification in `.jidoka/jidoka.toml` in its main checkout. `.jidoka/` is never committed (`/jidoka-setup` excludes it through `.git/info/exclude`), so run worktrees have no copy: Jidoka reads the main checkout the run records.

```toml
[verify]
command = ["make", "check"]                               # required: the full verification
ticket = ["make", "check-quick"]                          # optional: tickets-verified; falls back to command
timeout-minutes = 30                                      # optional: default 30
windows-command = ["pwsh", "-File", "check.ps1"]          # optional: falls back to command
windows-ticket = ["pwsh", "-File", "check.ps1", "-Quick"] # optional: falls back to windows-command, ticket, command
```

Each command is an argument array started directly, without a shell, so it behaves the same on Linux and Windows. Unknown keys are refused. `jidoka run gate <id> verified` runs `command` (`windows-command` on Windows); `tickets-verified` runs `ticket` when set. The gate:

1. checks the run is running and the gate applies (`tickets-verified` only in Full Build with a ticket in progress or unticketed work);
2. refuses uncommitted changes (ignored files do not count), so the recorded commit is exactly what was verified;
3. refuses, recording nothing, when `.jidoka/jidoka.toml` or `[verify] command` is missing, and prints the expected shape;
4. runs the command in the worktree with stdin closed, logging to `logs/<run-id>/` in the [data folder](../README.md#where-runs-are-stored);
5. discards the result when HEAD changed meanwhile;
6. records pass or fail from the exit status, bound to that commit, with command, exit status, duration and log path.

A failure prints the last 40 lines of the log and records `fail`. A command past `timeout-minutes` is stopped (whole process tree) and recorded as `fail`. Ctrl-C stops the tree, records nothing and exits 130. See [ADR-0028](adr/0028-jidoka-runs-the-verification-command-for-the-verified-gates.md).

### Compatibility command

A project can also name a deterministic contract-diff command in the same file, for the compatibility Review in Check. The `[compat]` table is optional and independent of `[verify]`:

```toml
[compat]
command = ["oasdiff", "breaking", "--fail-on", "ERR", "{base}:openapi.yaml", "openapi.yaml"] # required in the table
windows-command = ["pwsh", "-File", "compat.ps1", "{base}"]                                 # optional: falls back to command
```

Other examples: `["cargo", "semver-checks", "--baseline-rev", "{base}"]` for a Rust library crate, `["buf", "breaking", "--against", ".git#ref={base}"]` for protobuf. Commands are argument arrays started without a shell, and unknown keys are refused, as for `[verify]`.

`jidoka run compat <id>`:

1. prints that no command is configured and exits 0, recording nothing, when the main checkout's `.jidoka/jidoka.toml` has no `[compat]` table;
2. needs the run's worktree and base commit;
3. replaces `{base}` in every argument with the run's base commit (the full SHA) and also sets `JIDOKA_BASE_COMMIT` to it;
4. runs the command in the worktree, uncommitted changes included, with stdin closed and the 30-minute timeout, logging to `logs/<run-id>/compat-<time>.log` in the [data folder](../README.md#where-runs-are-stored);
5. records an `activity` run report with the command, how it ended, the base, HEAD and the log path;
6. prints the log's last 40 lines and the outcome.

Exit 0 means the tool found no break, and `run compat` exits 0. Any other exit, or the timeout, means the tool reported a break or failed: `run compat` exits non-zero, and the agent records each reported break the spec does not approve as a Finding under `compatibility`. Ctrl-C stops the tree, records nothing and exits 130. `jidoka doctor` shows the table as the `compat-command` check. See [ADR-0051](adr/0051-a-configured-contract-diff-command-runs-in-the-compatibility-review.md).

## Change groups

A change that touches several repositories needs several pull requests. A **change group** links ordinary runs to one shared spec so related runs are found together. Membership leaves stages, gates and cleanup as they are; attach runs with `jidoka group add`. The decisions are in [ADR-0012](adr/0012-change-groups-link-runs-through-a-server-owned-groups-file.md).

| Command | Purpose |
| --- | --- |
| `jidoka group create "<title>" --spec <url\|path> [--run <id>]...` | Create a group, print its ID (`g1`, ...). The spec is a web link, also to one comment (see `--spec` above), or a local file (stored as an absolute path). |
| `jidoka group list [--json]` | List the groups, across sessions and checkouts. |
| `jidoka group inspect <group-id> [--json]` | Show spec, members (repository, pull request, stored state, last check) and a summary such as `2 of 3 attached PRs merged`. |
| `jidoka group add <group-id> <run-id>` | Attach a run (a run is in at most one group). |
| `jidoka group remove <group-id> <run-id>` | Detach a run, also one whose record is gone (`run missing`). |
| `jidoka group delete <group-id>` | Delete a group that has no runs. |
| `jidoka group milestone add <group-id> "<text>"` | Create a pending milestone, a named condition such as "Bicep module v2.4.0 published" (`m1`, ...). |
| `jidoka group milestone remove <group-id> <milestone-id>` | Delete a milestone no dependency uses. |
| `jidoka group depend <group-id> <run-id> --on-pr <run-id>` | Make a run wait for another member's pull request to merge (`d1`, ...). |
| `jidoka group depend <group-id> <run-id> --milestone <milestone-id>` | Make a run wait on a milestone. |
| `jidoka group undepend <group-id> <dependency-id>` | Remove one dependency. |
| `jidoka group confirm <group-id> <milestone-id> [--evidence <url>]` | Record that a milestone happened, for every waiting run, with time and optional `http(s)` evidence URL. Refused when already confirmed. |
| `jidoka group reopen <group-id> <milestone-id>` | Return a milestone to pending, clearing time and evidence. |

- A grouped run cannot be deleted from the dashboard (409).
- `group inspect` and the dashboard read the pull request state the dashboard already stored (never the host), and only for the run's current pull request URL; otherwise the member is `unchecked`.
- Dependencies are advisory: `group inspect` lists them, `jidoka run next` shows them in Finish, nothing blocks. Both ends must be members, a run cannot wait on its own pull request, pull request dependencies cannot cycle, and `group remove` refuses a run that waits or is waited on. A pull request dependency clears only when the upstream run's current URL has state merged, and not when that pull request merged during a Rework without its fixes ([ADR-0044](adr/0044-a-rework-can-start-from-done-while-the-pull-request-is-open.md)). A merged pull request never confirms a publication or deployment milestone. See [the multi-repo guide](multi-repo.md) and [ADR-0013](adr/0013-group-dependencies-are-advisory-conditions-stored-in-the-group.md).
- The dashboard's read-only Change groups section (below On the line) has a row per group; selecting the title lists members (pull request link and state), dependencies (cleared or pending) and milestones (confirmation, evidence, waiting runs). It is hidden when `/api/groups` is unavailable.
- API: `GET /api/groups[/<id>]`, `POST /api/groups`, and `POST /api/groups/<id>/` with `add`, `remove`, `delete`, `milestones`, `milestones/remove`, `depend`, `undepend`, `confirm` or `reopen`. POSTs need the CLI token.

## Security

The server listens only on localhost but has no user authentication. Other users on the same machine can read and change run titles and project paths; use it only on a trusted machine.
