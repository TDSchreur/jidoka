## Changed

- The starter policy now reviews in Check with `gpt-6.3-astra`, falling back to `gpt-6.2-astra`, on Codex, and with `gpt-6.3-astra`, `gpt-6.2-astra`, then `claude-sonnet-5.5` on Copilot CLI (`gpt-6-astra` left that list). `jidoka install` and the automatic version refresh replace the policy file, so save a custom one first. A run already started keeps its recorded models (#822).
