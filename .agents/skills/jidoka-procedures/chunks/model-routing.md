# Model routing

The workflows read this at the start of each Stage they have, and again at the start of every Rework and every Check pass after it.

A run can carry a model-routing selection: the model and effort each Stage's agents run on. The policy file can describe several agents; the run records only the entry of the agent named with `--agent` at start. The coordinating session, which is you, keeps its own model: you talk to the user, report to the dashboard and run the `jidoka` commands. A routed Stage hands its work to fresh agents started on that Stage's model and effort.

## Reading the selection

Read it with `jidoka run inspect <id> --json`. `model_routing` holds `agent` (`claude`, `codex` or `copilot`), `stages`, `overrides`, and optional `complex` choices; both map a Stage (`define`, `build`, `check`, `finish`) to a `model` and an optional `effort`, plus an optional `fallbacks` list of further `model`/`effort` choices in order of preference. The choice for a Stage is `overrides.<stage>`, otherwise `stages.<stage>`. The Stage is not routed, and keeps the session's model, when:

- the run has no `model_routing`, or neither map has the Stage;
- `agent` is not the agent you are running in;
- `jidoka doctor` warned that the policy cannot apply here.

Define routes only what can be handed off: fact-finding lookups in every mode, and spec and ticket writing when the run has them. A `jidoka-fast` run or a small change (a clear, bounded request planned in the conversation, without a spec or tickets) has no spec or tickets, so only its lookups are routed, and a run with no lookups has nothing to route. Finish is routed in every mode, because the cheaper model saves tokens on the pull request text. Build and Check are routed as above.

## Starting a routed agent

- On Claude Code, the Agent tool's `model` accepts only the aliases `opus`, `sonnet`, `haiku` and `fable`, so pass the recorded model only if it is one of them. Set `effort` to the recorded effort, and start a fresh subagent, never a fork, because a fork ignores `model`.
- On Copilot CLI:
  - Start a fresh agent with the `task` tool, passing the recorded model as `model` and the recorded effort as `reasoning_effort`. The model must be an exact ID.
  - An unknown or unavailable model silently runs on the session's model, so when the agent finishes, check the model it ran on: `usage.model` of the `session.usage_record` events whose top-level `agentId` is that agent's (for example `jq -r 'select(.type=="session.usage_record" and .agentId=="<agent-id>") | .data.usage.model' events.jsonl`), in the session's `events.jsonl` under `$COPILOT_HOME/session-state/<session-id>/` (`~/.copilot/session-state/<session-id>/` when `COPILOT_HOME` is not set). The `model` in the agent's start and completed events is only what was requested.
  - Compare the models you read with the requested one before writing the Stage summary. Any record with a different model is a failed switch: keep the agent's work and report it as Reporting below says. With no record for the agent, you cannot confirm the model, so report it as not applied with that reason. `jidoka-code-review` does this check for the review agents it starts and reports the result to you.
- On Codex, start the agent with `spawn_agent`, passing the recorded model as `model`, the recorded effort as `reasoning_effort` (left out when there is none) and `fork_turns: "none"`, because a full-history fork, the default, keeps your model and effort and takes no overrides. Keep `fork_turns: "none"` when you fall back to no model and effort, and put all the agent needs in `message`. Report a rejected model only after a call that passed it was rejected.
- A choice with `fallbacks` is an ordered list: the choice itself, then each fallback. Start the agent on the first entry with that entry's own effort. When the host rejects the model, or on Copilot CLI the check above finds another model ran, discard that attempt and start a fresh agent on the next entry. Never pair an entry's model with another entry's effort.
- If no entry's model is one the host takes, or the host refuses a setting (such as a Claude Code that rejects `effort`), start the agent with neither model nor effort, so an effort is never paired with a model it was not chosen for. When every entry failed, report it with the "no listed model was accepted" line from Reporting.
- Give each agent what it needs to work alone: the run's worktree, the saved plan or spec by path or URL (the agent reads it itself, not a coordinator summary), its task and the skill to follow. For a ticket that changes an agent skill, also point it to "Changing agent skills" in the procedures. It reports back to you, and you record its result on the run.

## Per Stage

- **Define**: the interview (jidoka-grill-with-docs) stays with you, because it is a conversation with the user. Fact-finding lookups in the code or docs run in agents on the define choice in every mode; so do writing the spec and writing the tickets, when the run has them (never in `jidoka-fast` or for a small change).
- **Build**: each ticket runs in its own fresh agent on the build choice, one at a time in the run's worktree, following the workflow's build skill; so do a Rework's fixes. You still run the verification the workflow requires (or confirm the agent ran it on exactly this code) and update the run's tickets and Stage.
- **Check**: tell `jidoka-code-review` the check choice, because its Standards and Spec sub-agents are the agents to route. Run `jidoka-security-review` on the check choice only when you start it as a separate agent the same way. Run inline in your own session, it uses your model: do not claim a switch for it.
- **Finish**: an agent on the Finish choice writes the pull request description, and every CI repair goes to a fresh agent on the effective Build choice, even when that is your own model, because the agent's small context is what saves tokens. If a task is unrouted, keep it on the coordinator. You run `jidoka pr open`, `jidoka pr wait` and `jidoka pr sync` yourself.

When a Stage is not routed, do its work as the workflow says, without handing it to agents for routing's sake.

## Reporting

Say what happened in each Stage summary, with one of these:

- "Build agents ran on sonnet, effort low", when the Stage was routed and the agents ran as recorded.
- "model routing not applied: <reason>", when the Stage is not routed for one of the reasons above (for Define with no lookup to route, "Define stayed on the session model: no lookups to route"), or the host refused a setting.
- "model routing not applied: no listed model was accepted (<reason>)", when every entry failed (the host rejected each model, or on Copilot CLI each attempt ran another model) and the agents ran on the session's model; give the host's reason, such as the rejection message.
- "model routing not applied: Copilot ran <actual> instead of <requested>", when the check on Copilot CLI above finds a silent fallback and no later entry is left to try.
- "Build agents ran on <fallback model>, effort <effort> (<first model> was not available)", when a later entry was used.
