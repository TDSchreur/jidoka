# Workflows and skills

What each workflow mode does, which skills it runs, and how to prepare a repository.

The workflow skills [`jidoka-full`](../.agents/skills/jidoka-full/SKILL.md), [`jidoka-balanced`](../.agents/skills/jidoka-balanced/SKILL.md), and [`jidoka-fast`](../.agents/skills/jidoka-fast/SKILL.md) coordinate the flow using skills from [mattpocock/skills](https://github.com/mattpocock/skills) and [github/awesome-copilot](https://github.com/github/awesome-copilot). After installing the skills, ask your coding agent to run one of them on your task. See [skills/README.md](../skills/README.md) for the upstream origins.

## First use in a repository

Run `/jidoka-setup` once in each repository before the first workflow run. It records the repository's issue tracker (GitHub, Azure Boards, or local Markdown files; Forgejo is no issue tracker, so it recommends local Markdown for a Forgejo repository), triage labels and domain-doc layout in `.jidoka/agents/` and the verification command in `.jidoka/jidoka.toml`. The `.jidoka/` folder is kept out of git through the clone's `.git/info/exclude`, so the repository gains no Jidoka files and there is nothing to commit; run it once in each clone that uses Jidoka. Run it in your normal checkout. Each workflow run starts in a fresh worktree, which does not receive ignored files, so the run copies `.jidoka/agents/` from the original or main checkout, and the verification gates read `.jidoka/jidoka.toml` from the main checkout. Running the skill again in a repository whose older setup committed `docs/agents/`, `jidoka.toml` or an `## Agent skills` section moves them into `.jidoka/` and leaves the removals for you to commit. `/jidoka-full` stops at the start of Define when `.jidoka/agents/issue-tracker.md` exists neither in the worktree nor in the original or main checkout. `/jidoka-balanced` and `/jidoka-fast` need it only when a run reads or publishes a spec or tickets in the tracker; a clear, bounded request planned in the conversation runs without it. A run whose plan exists only in the conversation saves its plan and acceptance criteria in the file `jidoka run begin` and `jidoka run inspect` show as the plan path (in the Jidoka data folder, so it outlives the worktree) and records it with `--spec`, so another session can continue from `jidoka run inspect` without the original chat.

## Workflow modes

Jidoka has three workflow modes that trade speed against rigor: `/jidoka-full` favors quality, `/jidoka-fast` favors speed, and `/jidoka-balanced` sits between them. All three report progress to the dashboard and end with the same Finish stage; `/jidoka-fast` skips Check. Each run uses its own fresh git worktree based on `origin/<base branch>`, so several runs can proceed at once. Start the run in a fresh, dedicated worktree if your agent environment provides one, or the workflow creates one next to the repository. The original checkout is not modified, and the worktree is kept after the pull request opens until the pull request merges and you remove it with `jidoka run cleanup`.

| Stage | `/jidoka-full` (quality) | `/jidoka-balanced` | `/jidoka-fast` (speed) |
| --- | --- | --- | --- |
| Define | Always grills with [`jidoka-grill-with-docs`](../skills/jidoka-grill-with-docs/SKILL.md) ([`jidoka-grilling`](../skills/jidoka-grilling/SKILL.md), [`jidoka-domain-modeling`](../skills/jidoka-domain-modeling/SKILL.md)), writes a spec with [`jidoka-to-spec`](../skills/jidoka-to-spec/SKILL.md), and breaks it into tickets with [`jidoka-to-tickets`](../skills/jidoka-to-tickets/SKILL.md) | Uses a clear request as the spec, otherwise one [`jidoka-to-spec`](../skills/jidoka-to-spec/SKILL.md) pass without grilling (tracker setup only when it reads or publishes tracker specs or tickets); always writes explicit acceptance criteria; [`jidoka-to-tickets`](../skills/jidoka-to-tickets/SKILL.md) only for multi-piece work; [`jidoka-grill-with-docs`](../skills/jidoka-grill-with-docs/SKILL.md) only when ambiguity blocks implementation | Uses a clear request as the spec with a short plan and acceptance criteria, no tracker setup for a clear request; [`jidoka-grill-with-docs`](../skills/jidoka-grill-with-docs/SKILL.md), [`jidoka-to-spec`](../skills/jidoka-to-spec/SKILL.md), and [`jidoka-to-tickets`](../skills/jidoka-to-tickets/SKILL.md) only when needed |
| Build | [`jidoka-implement`](../skills/jidoka-implement/SKILL.md), test-first with [`jidoka-tdd`](../skills/jidoka-tdd/SKILL.md) when project instructions allow | [`jidoka-implement-balanced`](../skills/jidoka-implement-balanced/SKILL.md): implements each ticket, then adds appropriate behavior tests using [`jidoka-tdd`](../skills/jidoka-tdd/SKILL.md)'s test-quality rules, without red-green cycles or seam approval | [`jidoka-implement-fast`](../skills/jidoka-implement-fast/SKILL.md): implements directly; tests only where useful |
| Check | [`jidoka-code-review`](../skills/jidoka-code-review/SKILL.md) and [`jidoka-compat-review`](../skills/jidoka-compat-review/SKILL.md); [`jidoka-security-review`](../skills/jidoka-security-review/SKILL.md) when the change meaningfully affects a security boundary or sensitive data flow, or when requested. Rework fixes receive proportionate follow-up checks | One initial [`jidoka-code-review`](../skills/jidoka-code-review/SKILL.md) and one [`jidoka-compat-review`](../skills/jidoka-compat-review/SKILL.md); the coordinator checks small fixes, with scoped follow-up reviews for substantial or uncertain fixes. [`jidoka-security-review`](../skills/jidoka-security-review/SKILL.md) runs when the change meaningfully affects a security boundary or sensitive data flow | Skipped; Build ends with a compatibility self-check instead |
| Finish | [`jidoka-pr`](../skills/jidoka-pr/SKILL.md) writes the description and opens a pull request against the selected base branch, then the agent watches its CI, fixes failures with new commits and merges the base branch in when the pull request falls behind, until it is up to date and green. A review comment or request that needs a change goes back for a Rework, never as a commit in Finish | Same | Same, but the Rework returns to Build only and goes straight back to Finish, so no review runs on the follow-up. A follow-up that changes a public contract or is bigger than the original change needs a new `/jidoka-balanced` run |

`/jidoka-fast` saves time through lighter planning and no Check stage, but still follows project test instructions, runs the project's full verification on the final candidate through `jidoka run gate <id> verified`, and waits for green CI. All modes work sequentially in one worktree, handing each ticket to a fresh agent only when [model routing](model-routing.md) routes Build. Project instructions govern test scope and cadence; use targeted or quick checks during iteration. Run full project verification before the pull request, reusing a passing result while the checked code and relevant inputs remain unchanged. The workflows share run reporting, continuation, workspace, tracker setup and pull request procedures in the installed [`jidoka-procedures`](../.agents/skills/jidoka-procedures/SKILL.md) skill.

For Codex, start a new chat in Worktree mode on the intended base branch and tell Jidoka to use that fresh worktree. The workflow verifies it is clean and matches the fetched remote base before creating the feature branch. Codex-managed worktrees may have their own lifecycle; retain the worktree while review follow-ups are needed. Depending on the sandbox, Git operations that write shared repository metadata, network access for fetch and GitHub, and dashboard access may still require permission. In other environments, configure the sibling worktree location as writable before starting the session if needed; that alone may not grant access to shared Git metadata.

In Full and Balanced, the agent commits the implementation before Check. [`jidoka-code-review`](../skills/jidoka-code-review/SKILL.md) reviews the committed diff since the run's base commit. For substantial or uncertain Rework fixes, the agent runs a scoped review. The coordinator checks small, clear fixes. A fix that meaningfully affects a security boundary or sensitive data flow gets another security review, as does a fix you ask to have reviewed.

Both modes also run [`jidoka-compat-review`](../skills/jidoka-compat-review/SKILL.md) during Check. The review uses the run's spec or saved plan and any configured contract-diff command as evidence. Each confirmed unapproved break becomes one `compatibility` Finding even if both sources report it. Approved breaks appear in the review record. The agent restores the contract through a Rework to Build or, with your decision, returns to Define to record the approved break and what callers must do. This applies at the Rework cap too. [ADR-0049](adr/0049-the-compatibility-review-always-runs-in-balanced-and-full.md) and [ADR-0051](adr/0051-a-configured-contract-diff-command-runs-in-the-compatibility-review.md) describe the checks.

The dashboard shows progress through the three Reworks as "Rework 1/3" and so on. The agent handles actionable Findings in the first two Reworks and can start the third on its own for wording fixes. Behavior fixes in the third Rework and all later Reworks need your decision. If a Finding is unresolved, the run blocks while the agent asks whether to rework, finish with eligible Findings listed in the pull request, or stop. To change the spec, the agent needs at least one `behavior` Finding and your decision to run `jidoka run rework <id> --to define --decision "<your decision>"`. It edits the existing spec and adds new tickets while leaving completed tickets closed, then returns through Build and Check in that same Rework.

In Finish, a pull request review Finding (`review`) or a Finding from you (`user`) can start a Rework on the same pull request and count toward the same cap. This also works after the run is done while its pull request is open and it still has a worktree. See [ADR-0042](adr/0042-a-rework-can-start-from-finish-and-return-to-define.md) and [ADR-0044](adr/0044-a-rework-can-start-from-done-while-the-pull-request-is-open.md). `/jidoka-fast` takes these Reworks too, with the same cap and decision rule, but only back to Build: Build fixes the Findings, passes `verified` and returns straight to Finish, whose pull request description says that no review ran on the follow-up ([ADR-0053](adr/0053-jidoka-fast-takes-a-rework-from-finish-back-to-build.md)).

## Choosing a mode

- **`/jidoka-full`**: risky, complex, or poorly understood work where you want every requirement questioned and test-first development where project instructions allow it. Slowest and most token-intensive.
- **`/jidoka-balanced`**: everyday features and fixes that deserve tests and a review but not a full interview or red-green cycles.
- **`/jidoka-fast`**: small, clear, low-risk changes such as documentation, configuration, obvious fixes, or a small understood feature with behavior tests. No review stage.

Use `/jidoka` to assess the request and select a workflow. An explicit workflow choice bypasses selection. `/jidoka` does not pick `/jidoka-fast` for a change expected to remove, rename or change a public contract (an HTTP route, CLI flag, configuration key, file format, exported API and so on): it picks `/jidoka-balanced`, so the compatibility review runs in Check, or `/jidoka-full` when the new contract or how callers move to it still needs design. Renames and deletions of internal code can still be Fast, and asking for Fast yourself still gets Fast ([ADR-0050](adr/0050-contract-changes-are-not-routed-to-fast.md)).

Because `/jidoka-fast` has no Check, its Build ends with a compatibility self-check before Finish: the agent checks the diff since the base commit against the compatibility line of the acceptance criteria, with [`jidoka-compat-review`](../skills/jidoka-compat-review/SKILL.md) when it is installed. On a break the plan does not approve it restores the contract, or blocks the run and asks you; a break you agree to is recorded in the saved plan as an approved break.

Each workflow skill is a short bootstrap: the agent starts the run with `jidoka run begin`, which prints the Define Stage's instructions, follows them, records gate results with `jidoka run gate`, and moves on with `jidoka run advance <id> --summary <stage>=<text>`, which records the summary and prints the next Stage's instructions. `jidoka run next <id>` prints the current Stage's instructions again, for example when a run is continued in a new session. The CLI owns the Stage order and the gates, so the agent loads only the current Stage's instructions. `advance` refuses to leave a Stage until its gates pass; for a stuck run, `jidoka run advance <id> --force --reason "<text>"` skips them and records the reason; `--skip-ci --reason "<text>"` skips only the CI result in Finish, for CI that cannot be read or is red only because the base branch is red; the pull request must still be open at the worktree HEAD. See [Reporting runs manually](runs.md#reporting-runs-manually) for the commands and [the ADR](adr/0001-cli-owns-stage-sequencing-and-gates.md) for the decision.

| Mode | Stages | Gates before leaving a Stage |
| --- | --- | --- |
| `/jidoka-fast` | Define, Build, Finish, with a Rework loop from Finish to Build | Build: all listed tickets done or an explicit unticketed declaration, `verified` on the current HEAD and `no-open-findings`. Finish: open pull request whose head matches the worktree, with CI passed or no checks, and `no-open-findings`. |
| `/jidoka-balanced` | Define, Build, Check, Finish, with a Rework loop | Build: all listed tickets done or an explicit unticketed declaration. Check: `checks-recorded`, `no-actionable-findings` (otherwise Rework to Build) and `verified` on the reviewed HEAD. Finish: as above, plus `no-open-findings` (otherwise a Rework, or each Finding dismissed or deferred). |
| `/jidoka-full` | Same as balanced | As balanced, plus a passing `tickets-verified` for each ticket attempt or the unticketed Build candidate. |

In Check, `jidoka run next` lists the applicable checks and the skipped ones with a reason. A check applies when the mode always runs it or when a path changed since the run's base commit matches its triggers. Balanced and Full always run the code and compatibility reviews. Fast skips Check. `run next` does not list the security review: in both modes the agent runs it when the change meaningfully affects a security boundary or sensitive data flow, and says why when it skips it.

The diagram shows the skills each mode runs, through Finish and the CI watch. Arrows between stages are labeled with the mode that takes them; `/jidoka-balanced` and `/jidoka-fast` run each Define skill only in the cases the table lists. Dotted lines show skills that another skill loads or applies, and the Rework loops from Check and Finish back to Build, or with `--to define` back to Define; a `/jidoka-fast` Rework goes from Finish back to Build only and returns to Finish without a Check.

```mermaid
flowchart TB
    start([jidoka run start]) --> define

    subgraph define [Define]
        direction TB
        grill[jidoka-grill-with-docs] --> spec[jidoka-to-spec] --> tickets[jidoka-to-tickets]
        grill -.-> grilling[jidoka-grilling]
        grill -.-> domain[jidoka-domain-modeling]
    end

    subgraph build [Build]
        impl[jidoka-implement] -.-> tdd[jidoka-tdd]
        implbal[jidoka-implement-balanced] -.->|test-quality rules| tdd
        implfast[jidoka-implement-fast]
    end

    subgraph check [Check]
        compat[jidoka-compat-review]
        review[jidoka-code-review]
        security[jidoka-security-review]
        compat --> gates[Check gates]
        review --> gates
        security --> gates
    end

    subgraph finish [Finish]
        pr[jidoka-pr] --> pull([Pull request to the selected base branch])
        pull --> ci{CI green?}
        ci -->|no, fix in a new commit and push| pull
        ci -->|yes| done([Ready for review])
    end

    define -->|/jidoka-full| impl
    define -->|/jidoka-balanced| implbal
    define -->|/jidoka-fast| implfast
    impl --> review
    impl --> compat
    implbal --> review
    implbal --> compat
    build -->|Full or Balanced, when security review applies| security
    check -.->|Rework: findings, at most 3| build
    finish -.->|Rework: review or user findings, same cap| build
    check -.->|Rework --to define: spec change| define
    finish -.->|Full or Balanced, Rework --to define: spec change| define
    gates --> pr
    implfast -->|/jidoka-fast self-checks in Build| pr
```

The [skill catalog](../README.md#skills-you-can-use-directly) lists the installed skills you can call directly.

## Agent comparison

Jidoka installs the same skills for Claude Code, Codex and GitHub Copilot, but the agents differ in a few places:

| | Claude Code | Codex | GitHub Copilot |
| --- | --- | --- | --- |
| Skills folder | `$CLAUDE_CONFIG_DIR/skills` or `~/.claude/skills` | `$CODEX_HOME` skills folder | `$COPILOT_HOME/skills` or `~/.copilot/skills` |
| Starting a skill | By name (`/jidoka`), or describe the task: the agent matches it to the skill descriptions | By name (`$jidoka`, or pick it with `/skills`). Since Codex CLI 0.176.0 the model sees only skill names and locations by default, so a described task may not start a skill. Optional: `omit_skill_descriptions = false` under `[features]` in `~/.codex/config.toml` (restart Codex) [restores the descriptions](https://learn.chatgpt.com/docs/build-skills) of all your skills | By name (`/jidoka`), or describe the task: the agent matches it to the skill descriptions |
| Model routing | Agent tool `model` and `effort` | Subagent model and effort settings | `task` tool `model` and `reasoning_effort` |
| Model names | Aliases only: `opus`, `sonnet`, `haiku`, `fable` | Plain text, not checked | Exact IDs such as `claude-sonnet-5.5` |
| Unavailable model | Not applicable | Not checked | Silently runs on the session's model |
| `jidoka doctor` model checks | Version and routed models and efforts | Skipped | Policy checks only; account access not checked |
| Usage logs | Read | Read | Read (`events.jsonl`) |
| Pause detection (usage limit, compaction) | Yes | Yes | Yes |
| Installed stage agents and read-only reviewers | No | No | No |

The last row is a difference from the [old project](https://github.com/TDSchreur/tds-factory), which installed them for every agent. See the [functionality comparison](reports/old-project-functionality-comparison.md).
