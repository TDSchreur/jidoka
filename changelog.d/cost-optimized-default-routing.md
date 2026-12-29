## Changed

- The starter policy now optimizes for cost and uses no Astra, Fable or Opus model. Check now uses `gpt-6.2-sol` on Codex (was `gpt-6.2-astra`), and `gpt-6.2-sol` then `claude-sonnet-5.5` on Copilot CLI (was `gpt-6.2-astra`, `gpt-6-astra`, `claude-sonnet-5.5`). The `complex` choices now use `sonnet` on Claude Code (was `opus`) and `claude-sonnet-5.5` on Copilot CLI (was `claude-opus-5.5`), still at high effort. `jidoka install` and the automatic version refresh replace the policy file, so save a custom one first. A run already started keeps its recorded models (#841).
