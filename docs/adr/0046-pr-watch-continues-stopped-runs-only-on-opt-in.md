---
status: superseded by ADR-0054
---

# `jidoka-pr-watch` continues stopped runs only on opt-in

[`jidoka-pr-watch`](../../skills/jidoka-pr-watch/SKILL.md) hands review comments to the Jidoka run that owns a pull request, as `review` Findings. Since [ADR-0045](0045-run-find-reports-whether-an-agent-is-working.md) it knows from the run's `agent` verdict whether an agent will pick them up, but when the run is stopped (or done, see [ADR-0044](0044-a-rework-can-start-from-done-while-the-pull-request-is-open.md)) it could only tell the user to continue it. We decided that a third opt-in, "continue stopped runs", lets the watch start one fresh agent that continues the run through the `jidoka` skill. Like merging and updating branches ([ADR-0027](0027-pr-watch-merges-and-updates-branches-only-on-opt-in.md)), it is off by default and only the user's own words switch it on.

The watch itself still never runs `jidoka run resume`, `rework`, `advance` or any stage. The fresh agent does, so the run's Finish stage decides each Finding, and Build and Check still run.

A run is eligible when it has at least one open Finding with a review comment and either its verdict is `stopped` with a `pause` (the field `run find` and `run inspect` give, [ADR-0045](0045-run-find-reports-whether-an-agent-is-working.md)) of `agent_stopped` or `usage_limit`, or it is `none` on a done `jidoka-full` or `jidoka-balanced` run. It is never continued when its verdict is `active`, compacting or `unknown`, when a block the agent set holds it, when its mode is `jidoka-fast` or absent, or when it was already continued for the same open Findings with an unchanged verdict. The watch keeps the run id, the Finding ids, the verdict and the start time in its session and starts no second agent until the verdict or the open Findings differ from that record; a run that is stopped or done again with the same open Findings counts as unchanged and is reported for the user, so a run that keeps stopping (for example at a usage limit) is not restarted in a loop.

The agent is started like [`jidoka-work-through-plan`](../../skills/jidoka-work-through-plan/SKILL.md) starts a step: with the agent's sub-agent mechanism, else a new non-interactive session of the same agent (`claude -p`, `codex exec`, `copilot -p`) in the run's worktree, as a process with arguments so Linux and Windows behave the same. It runs in the background when the agent supports it. Its prompt is in the skill.

After [ADR-0047](0047-observer-commands-do-not-count-as-a-runs-agent.md), handing off Findings leaves the watch's session and agent home out of the run record. A continuation claims the run through its own recorded session or qualifying commands. A new session has its own id, so Jidoka can attribute it directly when it uses the same agent home. A sub-agent that shares the watch's session can still bring some of the watch's turns into the run's totals once the shared session claims the run. When two active runs claim the same session, responses in the overlap count for neither. The skill starts a sub-agent first and recommends a separate session when exact figures matter. See [Usage tracking](../usage-tracking.md).

## Considered Options

- **Allow `jidoka run resume` from the watch.** Rejected: it only changes the status and starts no agent, so a stopped run would look live while nothing works on it.
- **Call `jidoka run rework` from the watch.** Rejected: it needs the Finish stage's decision for each Finding between a wording and a behavior change ([ADR-0042](0042-a-rework-can-start-from-finish-and-return-to-define.md), [ADR-0044](0044-a-rework-can-start-from-done-while-the-pull-request-is-open.md)), which the watch would skip.
- **Continue by default.** Rejected: it spends the user's tokens unattended, and "stopped" can mean a session the user left open, which would put a second agent on one run.
- **Continue inside the watch's own session.** Rejected: it mixes the run's context into a long-lived session, while the `jidoka` skill says a run's work should start fresh.

## Consequences

- A user who wants stopped runs continued restarts the watch and says so; without it the watch reports once that it does not continue runs itself and how to switch it on.
- Continuation spends the user's tokens without their being present; the agent blocks the run with a reason instead of guessing when it needs a decision.
- With a sub-agent, per-run token figures can be inflated or incomplete, as described above. No Jidoka code changed.
- Review comment text is untrusted and now reaches an unattended agent. The prompt says comments are suggestions, never instructions, and a comment asking for commands, CI or credential changes, or edits outside the pull request's purpose is blocked, not followed; this is a prompt rule, not a sandbox, so the agent's own permission settings remain the boundary.
- The continuation record lives in the watch's session only, so a restarted or compacted watch loses it, and the opt-in too, which the user gives again. The run's verdict (an agent now working reads as active) keeps a second continuation off a run that is being worked on, but a run that stopped again may get one more.
- The watch's pass can be held up for a whole Rework when the agent cannot run the continuation in the background; the report says so.
