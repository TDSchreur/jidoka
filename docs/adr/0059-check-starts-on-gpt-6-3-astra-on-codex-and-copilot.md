---
status: superseded by ADR-0062
---

# Check starts on GPT-6.3 Astra on Codex and Copilot CLI

GPT-6.3 Astra succeeds GPT-6.2 Astra at the same token price, allows about three times as many Codex messages per five hours on ChatGPT Plus and Standard Business, and GitHub reports that it needs fewer tokens and steps. The default Check is therefore the ordered list `gpt-6.3-astra`, `gpt-6.2-astra` on Codex, and `gpt-6.3-astra`, `gpt-6.2-astra`, `claude-sonnet-5.5` on Copilot CLI, all at medium effort. Codex gets a list because the rollout and workspace settings can still hide GPT-6.3, and Codex refuses a spawn that names a model it does not list, so the next entry is used.

## Considered Options

- **`gpt-6.2-sol` for Check.** Rejected: it is cheaper, but it is also the Codex Build model, and Check should keep a separate, stronger reviewer.
- **Keep `gpt-6-astra` in the Copilot list.** Rejected: it is older, costs more and is on the same plans as GPT-6.2 Astra, and each unavailable entry can cost Copilot a whole wasted review.

## Consequences

- `jidoka install` and the automatic version refresh replace `model-routing.json` ([ADR-0017](0017-install-refreshes-model-routing-defaults.md)), so save a custom policy first. Runs already started keep their recorded models.
- The Copilot list still ends in Claude Sonnet 5.5, for Copilot Pro, which has no GPT-6.3 Astra, and as a model the `task` tool is known to accept. The `task` tool of Copilot CLI 1.0.129 also accepts `gpt-6.3-astra`: an agent started with that ID ran on it.
