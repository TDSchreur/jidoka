# Token usage and request analysis

Jidoka reads the session logs your agents already write, to show what each run cost and where its model requests went. Run `jidoka --help` for commands.

## Token usage

The dashboard reads token counts from your agents' session logs and shows them per run, stage, model and ticket, with an estimated cost. It keeps only counts, identifiers, each call's reasoning effort and skill names ([runs](runs.md)): no conversation text, prompts, tool output or credentials.

- `jidoka run stats <id>` prints the breakdown (stage, model, ticket; Rework and unticketed work in own rows), totals per model and what the figures do not cover. Fresh splits into Subagents and Coordinator (Fresh minus Subagents); `n/a` stays `n/a`. `--all` adds totals over all runs and names those left out.
- The dashboard shows fresh tokens on a run's row and the breakdown per row, model (fresh tokens, cache reads, cost) and stage in its detail.

**Figures.** Every agent is normalized to four counts:

| Count | Meaning |
| --- | --- |
| Input | Input tokens not read from the cache. |
| Cache read | Input served from the cache. |
| Cache write | Tokens written to the cache. Where the log says so, the part with a one-hour lifetime is stored too, as `cache_write_1h`; it is not added again. |
| Output | Output tokens, including reasoning where the agent counts it in output. |

**Fresh tokens** (input excluding cache reads, plus cache writes and output) are the headline figure, with cache reads beside them. Reasoning is "of which", never added twice. Codex and Copilot report cached tokens inside input; the dashboard takes them out. An unreported count is `n/a`, never zero.

**Estimated cost.** API list prices times the counts, not a subscription charge. Built-in prices (`src/usage/cost.rs`, with source and date) cover the listed Claude models and OpenAI models with a Standard-tier price (<https://developers.openai.com/api/docs/pricing>, read 2026-12-29).

- Cost is computed when you look, never stored.
- Codex cached tokens use the cached-input rate; reasoning is billed as output.
- Claude cache writes have two rates: five minutes and one hour. Claude Code logs how many tokens had a one-hour lifetime. Copilot CLI counts all cache writes of a Claude model as one-hour when the record has `cacheTtlSeconds` 3600. When the lifetime is unknown, the five-minute rate is used, so the estimate can be too low. Runs that are not collected again keep the old five-minute estimate ([ADR-0058](adr/0058-the-run-record-stores-the-one-hour-part-of-cache-writes.md)).
- Requests over 272,000 input tokens use the long-context rates of models that list them (gpt-6.x, gpt-5.6-x, gpt-5.5, gpt-5.4). Claude Haiku 5.5 is priced for prompts up to 100,000 tokens only, so larger requests are underestimated ([ADR-0022](adr/0022-haiku-5-5-is-priced-at-its-short-context-tier-only.md)).
- An OpenAI row with cache writes is `unknown` (retention not reported).
- An unpriced model (such as `codex-auto-review` or `gpt-5-codex`) or a row with neither input nor output is `unknown`, never `$0.00`. Mixed priced and unpriced rows total as `>= $X (partial)` naming the unpriced models; with no priced row, `unknown`. In `/api/runs` unknown is `null`.
- Discounts and Priority, Flex, Batch or regional pricing are not applied.

**How a session is tied to a run.** Folder and time are never enough. A session counts when its id was recorded on the run, or its log holds a `jidoka run update` or `sync`, or `pr open`, `sync` or `wait` command naming the run (an id elsewhere does not count). `run inspect`, `run check`, `run stats` and an update that only records `review` Findings are observer commands. A pull request watch can inspect a run and hand off Findings without claiming usage or marking the run's agent active, and analyzing a run does not add the analyst's usage to it. The review-only update skips recording the caller's session ID and agent home. A continuation agent can claim the run through its own recorded session or qualifying commands. If it shares the watch's session, some turns from that shared session may also count. See [ADR-0047](adr/0047-observer-commands-do-not-count-as-a-runs-agent.md), [ADR-0064](adr/0064-reading-a-run-with-stats-or-check-does-not-claim-its-session.md) and [ADR-0046](adr/0046-pr-watch-continues-stopped-runs-only-on-opt-in.md), [ADR-0054](adr/0054-pr-watch-continues-stopped-runs-and-updates-behind-branches-by-default.md). The program may be `jidoka` or `jidoka.exe` (any case), also with a folder path using `/` or `\`.

- `jidoka run begin`, `start` and qualifying updates record the session id from the environment (`CLAUDE_CODE_SESSION_ID`, `CODEX_SESSION_ID`/`CODEX_THREAD_ID`, `COPILOT_AGENT_SESSION_ID`). Pass `--session <id>` when none is set.
- Each log entry goes to the stage, Rework and ticket the run was in then; work spanning two runs at once is not assigned.
- Subagent usage is counted once, in the stage and model it ran under, as a separate share. A usage row's `carried_over` field is the part of that share from work that started in another stage: a Codex turn, a Claude Code subagent since the coordinator's latest prompt logged as its own user message (a message queued while the subagent is still working is the same turn and starts no new work), or a Copilot subagent since its latest `user.message` (reuse of a Copilot subagent for new work has not been seen in real logs). Routing does not judge it in the later stage. Usage stored without the field keeps its old verdict until it is collected again, and saved warnings stay. A subagent log whose own commands (not inherited history) change the run's state, such as a qualifying `jidoka run update`, `run advance` or `pr open`, is the run's coordinator, such as a plan orchestrator's step agent: its model is not checked against the routing and it does not claim the session. A subagent that only reads the run, records review Findings, or records worker progress (`--finding-status <id>=fixed`, `--ticket-status`, `--ticket-report`, `--run-report`, `--activity`) stays a subagent; a delegated Rework fixer or ticket implementer is not a coordinator. A pull request watch's continuing sub-agent shares the watch's session, so its run can be charged some of the watch's own turns and part of its usage can count for no run; a new session avoids this ([ADR-0046](adr/0046-pr-watch-continues-stopped-runs-only-on-opt-in.md), [ADR-0054](adr/0054-pr-watch-continues-stopped-runs-and-updates-behind-branches-by-default.md)).

**Which folders are read.** The commands that record a session ID and `run advance` also record the agent's home folder (`CLAUDE_CONFIG_DIR`, `CODEX_HOME` or `COPILOT_HOME`, else `~/.claude`, `~/.codex`, `~/.copilot`) in the run's `agent_homes`; `jidoka run update --agent-home <agent>=<absolute-path>` sets one by hand. Usage and `run requests` read the recorded home, else their own environment's. The home must be absolute: a relative `CLAUDE_CONFIG_DIR` is not recorded (with a warning). When sessions are not found, the reason names the folders read; when reading was cut short, out of time or at its limit, that is the reason instead of "not found".

**Compressed Codex logs.** Codex may compress a rollout it has not changed for a week to `rollout-*.jsonl.zst`. Jidoka reads it like the plain file, decompressing in memory, and reads only the plain file when both exist. The size limit applies to the decompressed log.

**Coverage.** `tracked`, `partial` (unreadable log, stage with no data, unassigned work) or `not tracked`. Stored counts survive deleted logs.

**When it is collected.** In the background when a run changes stage, Rework, ticket or session and when it finishes, then again about 15 and 60 seconds later (logs arrive late); the whole run is recomputed, so nothing counts twice. Reading is bounded in time, log count and size and does not follow links out of the log folders. On start the dashboard recollects `not tracked` runs with sessions finished in the last seven days.

## Pauses and requests for attention

The dashboard checks the coordinator logs of Claude Code, Codex and Copilot for user-input requests and finished responses while a run is active, and marks the run blocked with "Agent stopped; it may need you" under **Needs you**. The dashboard clears its own block when the session resumes; manual blocks and finished runs are untouched. `jidoka run resume` also holds while a question is still open in the log: only a question asked after the resume blocks the run again. Recording only `review` Findings on a run, as a pull request watch does when it hands over review comments, does not count as the agent resuming, so a stopped run stays blocked. `jidoka run find` and `jidoka run inspect` report such a run as `agent: stopped` with `pause: agent_stopped` (`usage_limit` and `compaction` for those pauses; `null` for a block the agent set), and a running run as `active` only while this watch can see its agent stop: with usage collection off, or no usage read for the run, they say `unknown` ([Runs](runs.md), [ADR-0045](adr/0045-run-find-reports-whether-an-agent-is-working.md)).

Codex can finish a coordinator turn while a subagent still works, and in the logs of [issue #448](https://github.com/TDSchreur/jidoka/issues/448) child messages did not start a new turn, so a finished Codex turn counts as needing attention even with a child outstanding (observed, not guaranteed; [ADR 0002](adr/0002-codex-attention-and-subagents.md)).

Pauses are what each agent logs, nothing more ([ADR-0035](adr/0035-usage-tracking-reads-only-what-each-agent-logs.md)):

| Agent | Pauses detected |
| --- | --- |
| Claude Code | Context compaction (`compact_boundary`), usage limits (rate-limit API error). |
| Copilot CLI | Context compaction (`session.compaction_start`) and usage limits (a `session.error` with `errorType` `quota`, seen in a 1.0.117 log, or `rate_limit`, documented but not yet seen in a log). |
| Codex | Context compaction (`compacted`, older `context_compacted`) and usage limits (a `task_complete` with the error `usage_limit_exceeded`; older Codex versions that do not log it show no usage-limit pause). |

- A usage limit that any session of a run hits after another session finished its response is the newer fact: the run shows "Usage limit reached", not "Agent stopped; it may need you".
- A pause ends at the next user or assistant message in any coordinator session of the run, not only the one that paused: a pause describes the run, and activity in another session means the run is moving again. This also covers a run continued in a new session after a usage limit. Context compaction clears itself, so it shows as blocked, outside **Needs you**; usage limits and unclear blocks stay under it.
- Pauses and idle gaps show in run details and `run inspect`. Active and auto-blocked runs are checked about once a minute; one idle for seven days is dropped.
- Attention detection works with token counts off (`jidoka dashboard --no-usage` or `JIDOKA_USAGE=off`).
- Browser notifications need the dashboard open and "Notify me" enabled.

**Validated.** Claude Code and Codex logs were inspected on a real machine, Copilot's events in real sessions; all three formats have fixture tests, and the Codex compaction shapes fixtures only. Log formats are not stable: when one changes, logs show `partial` or `not tracked`, not wrong numbers.

## Request analysis

`jidoka run requests <id>` shows how a run's model requests split over what they did; `--all` pools runs; `--json` gives data. It reads logs on demand and stores nothing; per request it keeps only time, token counts and a category.

- **Unit.** One model response; Claude Code's per-block repeats count once (largest of each count).
- **Which run.** The usage rule above (also `pr sync`): a recorded session id, or a shell command (Bash or PowerShell, script tools included) that runs a Jidoka command followed by the id. An id in output, a file or a prompt, or a command that merely names it (`grep`, `echo`), does not count. The id may be a variable set to a literal on the same line (`R=123 && jidoka run update $R`); `R=$(cat file)` is unknown. The shell tool is `Bash` or `PowerShell` in Claude Code, `bash` or `powershell` in Copilot CLI, and Codex commands are read as Bash. A request counts when it falls inside the run's time.
- **Overlapping runs.** A request two simultaneous runs could claim is in neither (not assigned).
- **Tool output.** Bytes of text its tool calls returned; each category shows the total and the most one request got.
- **Tokens.** The four counts are separate columns, never added (except the pooled fresh share); `n/a` means not reported.

### Categories

Each request has one category, the first match in this order (commands are read from the start of each shell-line part):

| Category | Commands |
| --- | --- |
| Workspace | `git worktree` (not `list`), `git clone`, `git symbolic-ref`, `jidoka run start` |
| Commit | `git commit`, `git add` |
| PR creation and push | `git push`, `gh pr create`, `gh pr edit`, `az repos pr create`, `az repos pr update`, `fj pr create`, `fj pr edit` |
| PR synchronization | `git fetch`, `merge`, `merge-base`, `pull`; `gh pr view` asking for `mergeStateStatus` |
| CI watch | `gh pr checks`, `gh run watch\|view\|list`, `gh api` on `actions/runs` or `check-runs`, `az pipelines runs`, `az repos pr policy list`, `az devops invoke` on pull request statuses |
| Verification | `cargo` (`test`, `fmt`, `clippy`, `build`, `check`, `nextest`), `rustfmt`, `pytest`, `npm`/`pnpm`/`yarn`/`bun` (`test`, `lint`, `build`, `run <those or check>`), `go` (`test`, `vet`, `build`), `dotnet` (`test`, `build`), `make` (`test`, `check`, `lint`), `verify.sh` |
| Continuation check | `jidoka run inspect`, `jidoka run check`, `git worktree list`, `git rev-parse --git-common-dir` |

Otherwise: only `jidoka run update` is standalone reporting; any other tool call is reading, editing, analysis (other `az` commands too); no tool call is text only.

- Commands are split at `&&`, `||`, `;`, `|` and line ends outside quotes (first 32 words; here-documents and comments ignored). Wrappers such as `sudo`, `time`, `env`, `timeout`, `nohup` and shell keywords are skipped.
- A command substitution counts as one word and its inner commands are classified too. A read-only helper in one or after a pipe (`cat`, `date`, `git rev-parse`, `tail`, `grep`) does not make a report chained; other programs are work of their own.
- A PowerShell command is read for the plain call, `&` and `.`, a quoted path, `;`, `&&`, `||`, `|`, line ends, `{ }` blocks, subexpressions, comments, here-strings and a literal variable (`$id = '123'`; names ignore case). Other forms claim nothing. `Get-Content`, `Select-Object`, `Select-String`, `Where-Object`, `Sort-Object`, `Measure-Object`, `Out-String`, `Out-Null`, `ConvertFrom-Json` and `Get-Date` count as read-only helpers; `Set-Location`, `Push-Location`, `Pop-Location`, `Write-Output` and `Write-Host` are ignored like `cd` and `echo`.
- A workspace request up to two minutes before the run's first mark counts. Script contents, `case`, functions and aliases are invisible.
- **Reporting.** A `jidoka run update` chained to other commands counts in the other work's category and also as chained reporting, beside the categories (shares still add up to 100%).

### Pooled view and subagents

- `--all` classes runs as completed (done, fully tracked usage), partial (done, usage incomplete) or open (running) and pools completed runs only; `--include-partial` adds the others, `--exclude <id>` (repeatable) drops one, such as a development run. Left-out runs are listed with reasons.
- Per category it shows median, 25th and 75th percentile, minimum and maximum of requests per run (zero when absent), pooled requests and share, fresh-token share and the four token columns. Under ten runs is called small.
- Subagent requests come from the session's subagent logs, are categorized by their own commands and marked `(subagents)`, with an `of which subagents` total line.

### Per agent

- **Claude Code.** The commands and other tool calls a `REPL` script makes count for the response that called the script, also when the script detached and its outcome arrived later. `REPL` and `Poll` themselves are not work of their own.
- **Codex.** Rollout files are read; a response ends at its token record and the calls since the previous one belong to it. A command is the literal in `tools.exec_command({cmd: "..."})`, or that of a direct shell call (`exec_command`, `shell`, `shell_command`, `container.exec`, `local_shell` or `local_shell_call`). It is never run; anything else (variables, templates, `apply_patch`, `write_stdin`, web or agent tools) counts as a tool call that is not a command. A command is read as PowerShell or Bash, by the shell of the call, or else the shell the rollout states for the session. Without either it is Bash.
  - **Claiming a session.** `jidoka run begin` and `start` record the first valid of `CLAUDE_CODE_SESSION_ID`, `CODEX_SESSION_ID` and `CODEX_THREAD_ID`; a qualifying `run update` records every valid one. Otherwise an executed qualifying `jidoka run update <id>` or `run sync <id>` claims it (ids in output, files or messages do not); the id may come from a shell variable set to a literal, also earlier in the rollout. The requests reader uses the same rule.
  - **Subagents.** A rollout with `thread_source` `subagent` or a `thread_spawn` source belongs to its root session, flagged as a subagent; responses count once by `response_id`, so replayed parent history adds nothing.
- **Copilot.** Sessions are read from `events.jsonl`. A request is a `session.usage_record`; the `assistant.message` with the same `apiCallId` holds its tool calls. Jidoka deduplicates Copilot usage by API call ID or, when that is missing, by the log event ID. Records with neither ID still count, with a warning that repeated records may inflate totals. `bash` and `powershell` commands are classified; every other tool call is reading, editing, analysis. Tool output is the text of each call's `tool.execution_complete` result. `sub-agent` requests are marked `(subagents)`. An unmatched usage record is `not categorized`. A session counts for a run by the usage rule above.
