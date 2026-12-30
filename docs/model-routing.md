# Model routing

Model routing lets you say which model and effort each Stage runs on, independently of the workflow mode. Jidoka records your choices on the run. Every Stage can be routed: the coordinating session keeps its own model and talks to you, and each routed Stage's work is handed to fresh agents started on that Stage's model and effort. Without a policy file, runs behave as before.

Write one policy file, `model-routing.json`, in Jidoka's config folder: `$XDG_CONFIG_HOME/jidoka/` (or `~/.config/jidoka/` when unset) on Linux, and `%APPDATA%\jidoka\` on Windows. A relative `XDG_CONFIG_HOME` is ignored. One file can hold independent settings for Claude Code, Codex and Copilot CLI, each under its agent's name in `agents`:

```json
{
  "enabled": true,
  "agents": {
    "claude": {
      "stages": {
        "define": { "model": "sonnet", "effort": "medium" },
        "build": { "model": "sonnet", "effort": "medium" },
        "check": { "model": "sonnet", "effort": "medium" },
        "finish": { "model": "haiku", "effort": "low" }
      },
      "complex": {
        "define": { "model": "sonnet", "effort": "high" },
        "build": { "model": "sonnet", "effort": "high" }
      }
    },
    "codex": {
      "stages": {
        "define": { "model": "gpt-6.2-sol", "effort": "medium" },
        "build": { "model": "gpt-6.2-sol", "effort": "medium" },
        "check": { "model": "gpt-6.2-sol", "effort": "medium" },
        "finish": { "model": "gpt-6-luna", "effort": "low" }
      },
      "complex": {
        "define": { "model": "gpt-6.2-sol", "effort": "high" },
        "build": { "model": "gpt-6.2-sol", "effort": "high" }
      }
    },
    "copilot": {
      "stages": {
        "define": { "model": "claude-sonnet-5.5", "effort": "medium" },
        "build": { "model": "claude-sonnet-5.5", "effort": "medium" },
        "check": {
          "model": [
            { "model": "gpt-6.2-sol", "effort": "medium" },
            { "model": "claude-sonnet-5.5", "effort": "medium" }
          ]
        },
        "finish": { "model": "claude-haiku-5.5", "effort": "low" }
      },
      "complex": {
        "define": { "model": "claude-sonnet-5.5", "effort": "high" },
        "build": { "model": "claude-sonnet-5.5", "effort": "high" }
      }
    }
  }
}
```

`jidoka install` replaces this policy with the defaults, printing the path. Automatic version refresh also replaces it. Custom settings are lost, so save a copy before installing or upgrading. A symbolic link is replaced rather than followed. `jidoka doctor --create-model-routing` can also create it explicitly, with all three agents or just the one named by `--agent`; see [Checking readiness](doctor.md).

- Each entry under `agents` is `claude`, `codex` or `copilot` and has `stages`, and optionally `enabled`. `stages` maps `define`, `build`, `check` and `finish` to a `model` and an optional `effort`; a Stage you leave out is not routed and keeps the session's model. `enabled` defaults to `true`; set it to `false` at the top to switch routing off for every agent, or inside an entry to switch off that agent only, without deleting anything. The defaults above favour cheap models to keep token use down. They use medium effort for Define, Build and Check because a Rework loop costs more than the extra reasoning, and low effort for Finish.
- A Stage's `model` is either one model name or an ordered array of `{ "model", "effort" }` entries: first choice, second choice and so on, for `stages` and `complex` alike. Use it when a model may not be available to every account or host, as with Copilot CLI's `task` tool, which runs a model it does not know on the session's model. With an array the Stage has no `effort` of its own, because each entry carries its own; an array has 1 to 5 entries and no model twice. The agents start on the first entry and move to the next when the host rejects the model (on Copilot CLI also when the session's usage shows another model ran); when no entry works, the Stage's agents run on the session's model and the Stage summary says so. On a running run, give `--model-routing` a comma-separated list for one Stage: `--model-routing check=gpt-6.2-astra:medium,claude-sonnet-5.5:medium`. `jidoka run next` and `jidoka run inspect` show the list as `a > b`, and `inspect` counts a request as met when subagents ran any listed model.
- Models and efforts are plain text of up to 64 letters, digits and `. _ : / -`. Jidoka keeps no list of valid models, so a new model works without a Jidoka release, and checking that your agent accepts a value is up to you. Copilot CLI entries are checked a little further, because it quietly ignores what it does not know: the model must not be a Claude Code alias (`opus`, `sonnet`, `haiku`, `fable`; Copilot needs exact IDs such as `claude-sonnet-5.5`), and the effort must be one of `none`, `minimal`, `low`, `medium`, `high`, `xhigh` or `max`.
- `jidoka run begin "title" --agent <claude|codex|copilot>` names the agent a new run is in; the workflow skills pass it for you. When creating a run without `begin`, `jidoka run start "title" --agent <claude|codex|copilot>` also names the agent. Jidoka reads the file once, records only that agent's policy on the run, and never uses another agent's:
  - The option is required, because the file cannot tell which agent is asking. Without it the start stops and names the agents the file configures. An agent with no entry, or a switched-off entry, is not routed; the first also prints a notice that says which entry to add.
  - `--agent copilot` records the `agents.copilot` entry like the others, and is not routed when the file has none.
  - Continuing a run keeps the recorded selection, so editing the file affects only runs you start afterwards.
- A file that cannot be read, is too large, is not valid JSON, has an unknown field, Stage or agent, repeats a key (an agent or a Stage), has an empty `agents`, or has a bad model or effort stops a new `jidoka run begin` or `jidoka run start` with the file path and the problem, naming the entry (`agents.codex`) when the mistake is in one. Every enabled entry is checked each time, so a typo in Codex's entry also stops a Claude Code or Copilot run until it is fixed. A policy with `enabled: false`, and a switched-off entry, are not checked.
- To give one Stage a different model on a running run, use `jidoka run update <id> --model-routing check=sonnet:medium` (the form is `<stage>=<model>[:<effort>]`; repeat the option for more Stages, and leave out `:<effort>` to set the model only). The options you give replace all earlier overrides, and `--clear-model-routing` removes them. The Stage must be `define`, `build`, `check` or `finish`, the model and effort follow the text rules above, and a run started without a policy has nothing to override. An override wins over the policy for that Stage only; the policy's own entries are not changed, and the override is kept when the run is continued.
- When a run's selection routes a Stage, the work of that Stage runs on the Stage's model and effort:
  - Define: the spec, the tickets and fact-finding agents. The interview stays with you, in the coordinating session. Fact-finding is routed in every mode. [`jidoka-fast`](../.agents/skills/jidoka-fast/SKILL.md) runs and small changes (a clear, bounded request planned in the conversation, without a spec or tickets) have no spec or tickets to write, so only their lookups are routed; with no lookups, Define stays on the session's model.
  - Build: each ticket, and each Rework, in a fresh agent.
  - Check: the review agents of [`jidoka-code-review`](../skills/jidoka-code-review/SKILL.md), [`jidoka-compat-review`](../skills/jidoka-compat-review/SKILL.md), and [`jidoka-security-review`](../skills/jidoka-security-review/SKILL.md) when it runs as a separate agent; run inside the coordinating session it keeps the session's model.
  - Finish: the pull request description uses Finish; CI diagnosis and fixes use effective Build. The coordinator runs the `jidoka pr` commands.
  - On Claude Code the agents are fresh subagents started with the Agent tool's `model` and `effort`, which accepts only the aliases `opus`, `sonnet`, `haiku` and `fable`. On Codex they use its subagent model and effort settings. On Copilot CLI they are subagents started with the `task` tool's `model` and `reasoning_effort`, which take exact model IDs; an unknown or unavailable model silently runs on the session's model, so compare the models `jidoka run inspect` shows with what you asked for.
  - Each Stage summary says which model and effort its agents ran on, or why routing did not apply.
  - Without a selection, or for a Stage the selection leaves out, the Stage works as before. [`jidoka-fast`](../.agents/skills/jidoka-fast/SKILL.md) has no Check, so its policy's `check` entry is ignored.
- `jidoka run next <id>` prints the current Stage's routed model and effort (the run's overrides first, then the policy file), or none when routing is off or leaves the Stage out. Only a routed Stage also gets the Model routing instructions for the run's agent, which say to hand the Stage's work to fresh agents on that model; `--json` carries the same as data.
- `jidoka run inspect <id>` shows each Stage's model and effort, or "not routed", under "Model routing", marks overridden Stages, and `--json` carries the selection in `model_routing` and, next to it, each routed Stage's computed verdict in `routing_verdicts` (the entries the dashboard shows). Under each routed Stage it also lists the models the run's [token usage](usage-tracking.md#token-usage) shows for that Stage by role, as `coordinator: <model> (effort high, 505,029 fresh); subagents: <model> (84,362 fresh)`, with the reasoning effort the logs recorded. The coordinator's fresh tokens are the Stage's fresh tokens minus the subagents' share; a model that both roles used appears in both, and a count the logs did not report stays `fresh n/a`, never zero. At Finish the line adds that coordinator usage is expected, because the coordinator opens the pull request, watches and syncs CI and writes summaries. When CI failed and no subagent ran the CI repair route, it also says so (`CI failed 2×; the CI repair route (...) was not seen in a subagent, so repairs stayed on the coordinator`):
  - An alias such as `sonnet` and an observed id such as `claude-sonnet-5-5` differ in form, so both are shown. Only subagents are routed, so the request is judged by the models subagents used in that Stage: it is met when one of them matches, even if the coordinator ran another model, and a coordinator on the requested model does not satisfy it when the subagents ran a different one.
  - When subagents ran and the requested model never appears among them, the line says `MISMATCH`. When usage is only partial it says the model was not observed, because it may be missing, and every observed line notes partial coverage.
  - A subagent is judged in the Stage its work started in ([ADR 0057](adr/0057-subagents-are-judged-by-the-stage-their-work-started-in.md)). A Build subagent whose last responses land after `run advance` still shows under Check, but Check does not judge it, and the line ends with `subagent usage of <model> was carried over from an earlier stage`. A subagent given new work in a later Stage is judged in that Stage. A row's efforts are not split this way, so a carried-over subagent on the same model as the Stage's own subagents still adds its effort.
  - A Stage with only coordinator usage (carried-over subagents aside) is neutral: it says `kept on the coordinator`, or `matches the request (kept on the coordinator)` when the coordinator's model matches, and never reports a `MISMATCH`, for the model or the effort.
  - A Stage with no usage rows, or a run whose usage is not tracked, says so.
  - The dashboard's run detail shows the same comparison in a Model routing table.
  - When an effort was requested, it is compared with the efforts recorded for the subagent models that match the request. A different effort is a `MISMATCH` (or "not observed" when usage is partial), and a log that records none says `effort not recorded`. Claude Code, Codex and Copilot record the effort of each call, so the comparison works the same for a Copilot run (against exact IDs such as `claude-sonnet-5.5`). A Copilot call whose model does not support effort records none, and then says `effort not recorded`.
  - The request counts as met when any one of the recorded efforts is the requested one. When the coordinator and the agents run the same model at different efforts, their efforts land in the same row, so the agents' effort cannot be told apart from the coordinator's. A row keeps at most eight distinct efforts.
  - Runs without a selection, or recorded in the earlier shape, show no Model routing section.

Copilot CLI is routed through the `task` tool's `model` and `reasoning_effort` options. Which models an account can use differs, and an unavailable one silently falls back to the session's model, so check the observed models in `jidoka run inspect`. After you edit `model-routing.json`, run `jidoka doctor`: a mistake in any enabled entry, even another agent's, stops a new `jidoka run begin` or `jidoka run start` for every agent.

Codex is routed through the `spawn_agent` tool's `model` and `reasoning_effort` options, with `fork_turns: "none"`. Without it Codex forks the full history, and such a fork keeps the session's model and effort.

After a routed Stage finishes, usage collection records a non-blocking activity report for each observed model whose subagent usage differs from its assigned model. Coordinator-only usage never warns, because the coordinating session keeps its own model, and neither does subagent usage carried over from an earlier Stage. `jidoka run inspect` shows these warnings and `--json` includes them in `run_reports`. Missing or disabled usage produces no warning. Each collection also withdraws saved warnings that the stored usage no longer supports, so a warning raised by an incomplete reading disappears. A saved warning stays while that usage still shows subagent usage of its model in its Stage, also when a later override allows the model; when a collection keeps the earlier usage, its warnings stay.

Codex automatic approval reviews (`codex-auto-review`) count toward token usage and remain visible in `jidoka run stats` and the usage rows. The model routing comparison excludes these reviews for both new and stored usage. Collecting a run again withdraws earlier warnings about these reviews; runs never collected again keep them.

## Complex work and CI repairs

An agent entry may contain an optional `complex` map with `define` and/or `build` model choices in the same format as `stages`. `run next` displays the applicable option; choose it with the existing `--model-routing` override and record the reason in `--activity` and the stage summary. Overrides replace the complete set, so repeat all overrides to retain them. Normal policy defaults remain unchanged.

The default `complex` choices use the same model as `stages`, at high effort. The defaults use no Astra, Fable or Opus model. If you want a stronger model, configure it in `complex` or `stages`.

For a Rework, the effective Build choice raises known lower host efforts to high and preserves stronger or unknown effort values. Finish uses its own choice for PR text and the effective Build choice for CI repair, in every mode. Every CI repair goes to a fresh agent on that choice, even when it is the coordinator's own model, because a small fresh context avoids re-reading the coordinator's long one. Finish usage is aggregated and cannot attribute a model to either task.

When overrides change, the run retains up to 32 distinct prior choices per Stage. Another distinct change is rejected at that limit. Inspect shows these assignments and judges aggregate model usage against current and prior choices; it cannot prove which assignment or rework used a particular effort. Unrelated subagent models still produce warnings while the stage is currently routed.
