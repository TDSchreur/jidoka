---
status: accepted
---

# CLAUDE.md imports AGENTS.md and Copilot reads it twice

`CLAUDE.md` contains only `@AGENTS.md`, so Claude Code loads the project instructions from the one file all three agents share. Copilot CLI loads both `CLAUDE.md` and `AGENTS.md`, so it reads the instructions twice. We accept the duplicate: it costs some context for one agent and keeps a single source of truth.

Rejected: a one-line `CLAUDE.md` that tells Claude to read `AGENTS.md` itself, because Claude follows an `@` import more reliably than an instruction to open a file. Rejected: a per-user `/instructions` toggle in Copilot CLI, because every contributor would have to set it and the repository cannot enforce it.
