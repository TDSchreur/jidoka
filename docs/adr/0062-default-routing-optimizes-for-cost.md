---
status: accepted
---

# Default routing optimizes for cost

The starter policy uses only mid-tier or cheaper models, so no Astra, Fable or Opus. A new release of one of those models does not reopen this; users who want a stronger model can configure one. Codex Check is `gpt-6.2-sol`, Copilot CLI Check is `gpt-6.2-sol` then `claude-sonnet-5.5`, all at medium effort, and the `complex` map raises the effort to high on Sonnet (Claude Code and Copilot CLI) or Sol (Codex) instead of naming a stronger model. This supersedes [ADR-0059](0059-check-starts-on-gpt-6-3-astra-on-codex-and-copilot.md) and the part of [ADR-0018](0018-finish-is-routed-in-every-mode-and-starters-offer-complex-models.md) that offers a stronger model for complex work.

## Considered Options

- **Keep Astra for Check.** Rejected: at list price it costs four times as much as `gpt-6.2-sol`.
- **Keep Opus for complex work.** Rejected: at list price it costs twice as much as Sonnet.
- **Sonnet only for Copilot CLI Check.** Rejected: Sol has the same list price up to 272K input tokens and keeps a second opinion from another model family.

## Consequences

- On Codex, Build and Check use the same model, so Check may miss more. This trade-off is accepted.
- Sonnet at high effort is not claimed to be as capable as Opus.
- Revisit this decision if missed defects or Reworks increase.
- `jidoka install` and the automatic version refresh replace `model-routing.json` ([ADR-0017](0017-install-refreshes-model-routing-defaults.md)), so save a custom policy first. Runs already started keep their recorded models.
- The `task` tool of Copilot CLI 1.0.129 accepts `gpt-6.2-sol`: a subagent started with that ID at medium effort ran on it.
