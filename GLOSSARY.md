# Glossary

**Run**: One piece of work carried through the Jidoka flow.

**Stage**: The current part of a run: Define, Build, Check, or Finish. Which Stages a run goes through, and in what order, depends on its Workflow mode and is owned by the CLI: a run changes Stage only through `jidoka run advance`, or through Rework.

**Gate**: A condition that must hold before a run may leave a Stage, such as all tickets done, verification passed on the head commit, a review recorded, or CI passed. Agents record manual Gate results with `jidoka run gate`; for `verified` and `tickets-verified`, `jidoka run gate` runs the Verification command and records its result. The CLI and dashboard share the same evaluation for local Gates. Advance evaluates live CI when required. Each accepted exit preserves its gate evidence for that stage pass.

**Verification command**: The project's verification, named as an argument array in the `[verify]` table of `.jidoka/jidoka.toml` in the main checkout, which is kept out of git (`command`, and optionally a quicker `ticket` command and Windows variants). Jidoka runs it without a shell on the run's clean worktree HEAD for the `verified` and `tickets-verified` Gates and records pass or fail from its exit status; agents cannot record those Gates themselves.

**Stage exit**: How a run left one Pass through a Stage: gates accepted, an override with its reason, an observed merge, or a Rework with its Finding. It keeps the evidence as it was at that moment, and is the only way a Stage changes. The gates supply the evidence of an accepted exit; the Stage exit alone decides where it leads, and only an exit from Finish carries the CI result that completes the run.

**Review**: One named check that the Check Stage runs on the diff, such as `code-review`, and that reports Findings. The Workflow mode and the changed paths decide which Reviews apply; the others are recorded as skipped when Check ends. Its result is recorded with `jidoka run gate <id> checks-recorded pass --check <name>`: the command line, the gate name and the run record still call it a check. The code calls it a Review, so it is not confused with the Check Stage.

**Needs you**: A blocked run that may require the user's attention. This includes requests for input, failures, usage limits and uncertain waits or blocks. Context compaction can clear on its own and stays visible as a blocked run on the line and in its detail.

**Agent liveness**: Whether an agent is working on a run, as `jidoka run find` and `jidoka run inspect` report it in `agent`: `active` (running, and the dashboard reads the agent's session logs, so a stop would block the run), `stopped` (blocked: by the dashboard when the agent's session stopped, otherwise waiting for the user), `unknown` (running, but the dashboard cannot confirm it would see a stop) or `none` (done). It is derived, never stored.

**Andon strip**: The top of the dashboard. It says that nothing needs you or turns amber and lists the runs that need you, with their projects and status reasons. These runs come first on the line, count in the page title and can be shown on their own with the waiting filter. Named after the signal board above a factory line.

**The line**: The dashboard's list of active runs (every run that is not done), one row each, with a rail of the four Stages that shows where the run is.

**Done** means Jidoka ended work on a run. Done runs appear under Completed in the dashboard. The run's Completion and its pull request state are recorded separately.

**Completion**: How Jidoka ended work on a done run: CI passed on the pull request's head (or the project has no CI), the pull request was seen merged, the Workspace was discarded, or an override with its reason. A run that finished before Completions were recorded may have none.

**Pull request state**: Whether a run's pull request is open, a draft, merged or closed. The dashboard server reads it from GitHub with `gh`, from Azure Repos with `az` or from Forgejo with `fj`, keeps it on the run and reads it again about once a minute until it is merged. When it cannot be read, it is unknown, with the reason; it is never guessed.

**Pull request host**: Where a run's pull request lives: GitHub (including GitHub Enterprise), Azure Repos or Forgejo; `jidoka pr host` names it. It is chosen from the pull request's URL, or for a pull request not opened yet from the origin remote (`github.com` and `*.ghe.com` are GitHub, `codeberg.org` is Forgejo) and the `jidoka.prProvider` setting. GitHub and Azure Repos offer the same things: reading a pull request's state and head, finding or opening a branch's pull request, and watching its checks to one CI outcome. Forgejo has basic support: opening a pull request and reading its state and head, without CI.

**Rework**: A return from Check or Finish to Build to fix actionable Findings, followed by another Check; with `--to define` it returns to Define first so the spec can change. In `jidoka-fast`, which has no Check, a Rework starts from Finish, returns to Build only and then goes straight back to Finish. A run that is done in Finish can also start one while its pull request is still open (read live from the host), unless it was completed by a merge or its worktree was cleaned up; the run then runs again, and the time it was done counts for neither its usage nor its pauses. A pull request that merges during a Rework lacks its fixes: the run is blocked instead of done, and the user chooses a follow-up pull request or discarding the run. Each Rework records the stage it started from, the stage it went to and the commit at that moment, and all Reworks share one count. A Rework starts only together with at least one open Finding, and the request classifies every open Finding exactly once as `wording` or `behavior` (`jidoka run rework <id> --finding <id>=<wording|behavior> ...`); the Coordinator judges each classification and the server rejects a missing, repeated or not-open Finding without changing the run. Every mode allows three without a cap decision; Rework 3 needs the user's decision when any included Finding is `behavior`, and a Rework with only `wording` Findings goes ahead without asking; Rework 4 onward always needs a decision, whatever the Findings. After the third, the user also decides whether to do another Rework, finish with the findings listed in the pull request, or stop. Findings alone never block a run; the run is `blocked` only while it waits for that decision.

**Finding**: One issue reported on a run: by a Review in Check, or in Finish by pull request review (`review`) or by the user (`user`). It is recorded with the name of the check that raised it, an optional location, one line of text, the reviewed commit and the Rework it sent back, if any. A `review` Finding can also record the review comment it came from, as a link to that one comment on the run's pull request; a run holds at most one Finding per review comment. Each has an id per run (`F1`, `F2`, …) and an outcome: `open`, `fixed` (with the commit that fixed it), `dismissed` (judged not worth fixing, with the reason) or `deferred` (left unfixed by the user's choice and named in the pull request, with the reason). Check cannot be left while a Finding is open, and an open Finding in Finish needs a Rework or another outcome. A done run takes new `review` and `user` Findings only while it can still start a Rework. A Rework classifies every open Finding as `wording` or `behavior`; one `behavior` Finding makes the whole Rework a behavior Rework.

**Workflow mode**: The workflow skill that carries a run: `jidoka-full` (quality), `jidoka-balanced`, or `jidoka-fast` (speed). Modes differ in how much Define, Build, and Check do.

**Model routing**: Choosing the model and effort each Stage's agents run on, independently of the workflow mode. The Coordinator keeps its own model; a routed Stage hands its work to agents started on the Stage's model, while conversation with the user stays with the Coordinator. It is not the same as workflow selection, which `/jidoka` does. A run records its model-routing selection when it starts.

**Coordinator**: The agent session that carries a run through its Stages. It talks with the user, records the run, hands routed work to other agents and checks what they return. Do not call it the coordinating session or the main agent.

**Small change**: A small, clear request planned in the conversation, without a spec or tickets. Its Define has no spec or tickets to route, as in `jidoka-fast`; only fact-finding lookups are routed.

**Model routing policy**: The user-owned file that describes model routing: for each agent (Claude Code, Codex, Copilot CLI), a model and optional effort per Stage. A Stage left out keeps the session's model. A run starts in one agent and records only that agent's part. Jidoka reads the file once, when a run starts.

**Setup**: Putting Jidoka's skills and default model routing policy in place for the chosen agents. `jidoka install` does it, and Jidoka keeps it current automatically after the binary changes version.

**Run context**: The recorded information a Coordinator uses to continue a run: the repository, the Workspace (worktree, branch and base commit), the workflow mode, a reference to the spec, the ordered tickets with their progress, the pull request, a short summary per Stage and the status reason. It holds references and summaries only, never transcripts or secrets. `jidoka run begin` and `jidoka run update` record it and `jidoka run cleanup` clears the Workspace from it; `jidoka run inspect` shows it. Anything a run never recorded is shown as unknown, not guessed, so a missing worktree, branch or base commit means "not recorded", not a path to look for. A done run's Completion says how Jidoka ended work and does not prove a merge; the pull request's state is read from the pull request.

**Repository**: The canonical main checkout of the project a run belongs to. Every linked worktree of a checkout has the same repository, so the dashboard groups their runs in one row.

**Status reason**: The recorded explanation of why a run is blocked. It can describe a wait for the user, a failure or an automatic pause such as context compaction.

**Continuing a run**: Starting a new session on an existing run. The session reads `jidoka run inspect <id>`, checks the recorded repository, worktree, branch, base commit and Git state, reports any difference to the user and never resets, cleans or discards work to make them match.

**Fresh tokens**: The headline token figure of a run: input excluding cache reads, plus cache writes and output. Cache reads are shown beside it, and reasoning is part of output and not added again.

**Session token**: The random value in the dashboard page that the page sends as `X-Session-Token` to delete runs. Any local process can read it through `GET /`, so it does not authorise POST.

**CLI token**: The random value the dashboard writes on each start to `session-token` in its data folder, readable only by the user. If the dashboard cannot write it, the dashboard exits. A POST without the right value gets 401. The `jidoka` CLI sends it as `X-Jidoka-Token` on every POST. It is never part of a response, and differs from the Session token.

**Token usage**: The tokens a run used, read from the agents' session logs and kept as counts per stage, model and ticket (plus the reasoning efforts the logs recorded), with the rework and work with no ticket in their own buckets. It is `tracked`, `partial` or `not tracked`, with the reason; unknown usage is never shown as zero. Subagent usage from work that started in an earlier Stage is carried over: it counts in the Stage it ran in, but Model routing judges it by the Stage its work started in.

**Estimated cost**: The cost of a run's token usage in USD, computed when it is shown as a token-based estimate at API list prices, not subscription charges, from Jidoka's built-in price table (per million tokens, Claude and OpenAI models) for each row, model, stage and run. A model without a price is `unknown`, never zero; a total that includes one is partial (`>= $X`). It is not stored.

**Pause**: A moment the agent's log shows work stopped: a usage limit or a context compaction. The dashboard keeps its kind and time, blocks a running run with the matching reason until later activity appears, and shows it on the run's timeline. A usage limit can need attention while context compaction clears on its own. A stretch of over 10 minutes with no activity that no pause explains is an idle gap. Claude Code, Codex and Copilot logs are checked. Copilot shows compaction, and a usage limit when its `events.jsonl` writes a `session.error` for a quota or rate limit. Codex shows compaction, and a usage limit only when its rollout writes the `usage_limit_exceeded` error, which older versions do not.

**Session claim**: Which agent sessions belong to a run: a session does when it executed a Jidoka command that names the run (`run update`, `run sync`, `pr open`, `pr sync` or `pr wait` followed by the run id; not `run inspect`, `run check` or `run stats`, nor a `run update` that only records `review` Findings, which observers such as a pull request watch or a run analysis run), including one run from inside a script tool, or when the run recorded the session's id. Only the session's own commands claim; a subagent's commands never do, and its logs count with the session that started it. Commands are read from the agent's tool calls, so a run id in tool output, a prompt or a file the agent read never counts. The rule is the same for Claude Code, Codex and Copilot, and Token usage and the request analysis both use it.

**Agent**: A coding agent Jidoka works with: Claude Code, Codex or Copilot CLI, named `claude`, `codex` or `copilot` on the command line and in a run. Each has its own Agent home and session log format, and Jidoka reads each format through one log adapter per Agent, with the same Session claim rule for all three. Do not call it the model or the tool.

**Agent home**: An agent's own folder, where it keeps its skills and session logs: `CLAUDE_CONFIG_DIR`, `CODEX_HOME` or `COPILOT_HOME` as the agent's environment sets it, otherwise `~/.claude`, `~/.codex` or `~/.copilot`. When the CLI records a session on a run, it records that agent's home with it, and Token usage and the request analysis read that agent's logs of the run there. The latest one recorded for an agent replaces the earlier one. A run without one is read from the agent home of the dashboard's or CLI's own environment.

**Model request**: One response from the model, counted once however many times its agent's log repeats it. It is the unit of the request analysis; user turns and individual tool calls are different units.

**Request category**: The kind of work a model request did, taken from the commands in its tool calls: workspace, commit, PR creation and push, PR synchronization, CI watch, verification, continuation check, reading/editing/analysis, or text only when it called no tool. Each request has exactly one category. Standalone reporting is a request whose only command updates the run; a run update chained onto another command counts in that command's category and is also counted as chained reporting, which is a count and not a category.

**CI outcome**: The single result of watching a pull request's checks for its current head commit: `passed`, `failed`, `cancelled`, `timeout`, `head-changed`, `no-ci` or `not-open`. Whether the branch is behind its base is reported next to the outcome and is not part of it. The run keeps each verdict (`passed`, `failed`, `cancelled`, `no-ci`) with its head commit, from `pr wait` and the CI gate, so `inspect` can tell whether CI failed and where the repairs ran.

**Workspace**: A run's own git worktree and feature branch, created from the pull request base branch, which the run records as its worktree, branch and base commit. `jidoka run begin` creates it.

**Run cleanup**: Removing a run's Workspace once its pull request is merged: `jidoka run cleanup <id>` removes the worktree and the local feature branch, never discarding uncommitted changes or commits that were not in the merged pull request, and clears them from the run context.

**Ticket plan**: The ordered list of tickets for Build, or the explicit declaration that Build is unticketed. The listed ticket marked in progress is the active ticket.

**Work attempt**: An identity for a listed ticket's current work or for an unticketed Build plan. Reopening a ticket or dropping it and then listing it again starts a new attempt. Full records the verified commit against the attempt.

**Ticket report**: A short, agent-reported skill or activity associated with a ticket in a run. Reports may be incomplete and are not independent proof of the work.

**Run report**: A short skill or activity associated with a run rather than a particular ticket. The agent reports activities and skills; Jidoka adds the workflow skill and the skills it finds in the agent's session logs. Reports may be incomplete and are not independent proof of the work.

**Reader**: The dashboard's view of a run's local spec or ticket, rendered from the Markdown file the run recorded. It shows only documents the run recorded, and says so when the file is no longer there.

**Timeline**: The marks a run records of when its Stage, Rework or active ticket changed, each with its time, Stage and optional Rework, ticket and activity, ordered by time. The dashboard builds a run's route from it, and Token usage is attributed by it.

**Pass**: One pass through a Stage on a run's Timeline, from its first mark to the next Stage's mark. Consecutive Build marks of the same Rework form one Pass, which lists the tickets worked on in it. A Rework adds a Build Pass and a Check Pass.

**Station**: One of the route's stops in the dashboard's run sheet. A run with a Timeline shows one Pass per stop; a run with no Timeline shows one Station per Stage, with its reports placed by Stage.

**Knowledge repo**: One ordinary repository per user that holds a platform's shared knowledge (which repositories exist, how they relate, conventions and learnings) and the specs of changes that need several repositories. It is a per-user setting, never worked through a run: agents read it in Define, record learnings in Finish and push to it directly.

**Change group**: A set of ordinary runs, in one or more repositories, linked to one shared spec for a change that needs several pull requests. A group has an ID (`g` and digits), a title and a spec, owns its membership, and never changes a member run's stages, gates or cleanup. A run is in at most one group. The dashboard server stores groups in `groups.json`.

**Milestone**: A named condition in a change group that a person confirms, such as "Bicep module v2.4.0 published". It is created once in its group (`m` and digits), referenced by every run that waits on it, and confirmed or reopened for all of them at once. A confirmation stores its time and an optional evidence URL, not who confirmed it.

**Dependency**: An advisory prerequisite in a change group (`d` and digits): a member run waits on another member's pull request being merged, or on a milestone being confirmed. Jidoka shows outstanding dependencies in group inspection and in Finish and never enforces them.

**Public contract**: Anything outside the changed repository relies on: HTTP routes, methods, status codes, headers, request and response fields and their types; GraphQL, gRPC or protobuf schemas; CLI commands, flags, arguments, output meant for scripts and exit codes; configuration keys, environment variables and their defaults; file, data and on-disk formats; database schema read by other code; events, messages and queue or topic names; exported library APIs (public types, functions, traits, modules); public URLs and documented links.

**Breaking change**: A change to a public contract after which an existing, correct caller fails or behaves differently: removing or renaming something, changing a type, a meaning or a default, making something optional required, or narrowing accepted input. Adding something optional is not breaking.

**Approved break**: A breaking change the spec names explicitly and the user agreed to.
