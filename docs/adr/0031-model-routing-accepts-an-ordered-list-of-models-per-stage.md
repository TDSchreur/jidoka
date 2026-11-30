---
status: accepted
---

# Model routing accepts an ordered list of models per Stage

A Stage had one model. When the host's subagent tool did not accept it (Copilot CLI's `task` tool did not accept `gpt-6.2-astra`), the Stage's agents silently ran on default models. A Stage's `model` can now be an ordered array of `{ "model", "effort" }` entries, for `stages` and `complex` choices and for every agent. Agents start on the first entry and move to the next when the host rejects the model; the string form still works, and the run record gains an optional `fallbacks` list.

## Considered Options

- **A separate `fallbacks` array next to `model` and `effort` in the policy file.** Rejected: two places to read for one choice, and no natural spot for each fallback's own effort. The policy file therefore has one ordered array of entries, each with its own `effort`.
- **Probe which models a host accepts and pick one in Jidoka.** Rejected: Jidoka keeps no list of valid models (a new model must work without a release), and the hosts expose no reliable way to ask.
- **Keep one model and tell users to edit the file when it fails.** Rejected: the failure is silent, so users find out only after the Stage ran on the wrong model.
- **Unbounded lists.** Rejected: at most five entries keeps the run record, `inspect` and the fallback procedure short.

## Consequences

- Breaking on 0.x for readers of the run record: `model_routing` choices may carry `fallbacks`. No migration; the changelog says so. The run record deliberately keeps the primary entry as `model` and `effort` and holds the rest in `fallbacks`, so existing readers of `model` and `effort` keep working; the rejected alternative above concerns only how the policy file is written.
- An array has no Stage-level `effort`; each entry carries its own, so an effort is never paired with a model it was not chosen for.
- `jidoka run inspect` counts a request as met when subagents ran any listed model, and a lower-priority entry raises no warning.
- The fallback itself happens in the coordinating agent, following the shipped procedures, because only the agent sees the host's rejection.
