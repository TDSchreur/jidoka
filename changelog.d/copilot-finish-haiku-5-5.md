## Changed

- The Copilot CLI starter policy now uses `claude-haiku-5.5` for Finish, because GitHub retired `claude-haiku-4.5` on 2026-12-14 except on annual Pro and Pro+ plans. `jidoka install` refreshes the policy file; if you maintain your own policy, change `claude-haiku-4.5` yourself. A run already started keeps its recorded model: `jidoka run update <id> --model-routing finish=claude-haiku-5.5:low` changes it (repeat your other overrides) (#816).
