---
status: accepted
---

# Project agent configuration lives in mirrored folders

`.agents/skills/` is the canonical home of the repository's own skills; Codex and Copilot read it. `.claude/skills/` holds copies for Claude Code. The dev-only `rust` skill is a thin pointer there, to avoid duplicating about 50 files. The reviewer agents live twice with the same content: `.claude/agents/*.md` (Copilot reads it too) and `.codex/agents/*.toml`. `tests/agent_config.rs` fails when a mirror drifts.

Scoped instructions stay only in `.github/instructions/` and are listed in the AGENTS.md "Scoped guides" section, which Claude and Codex follow. The same test checks that every instruction file is listed.

Rejected: mirroring the instructions into `.claude/rules/`, because Copilot CLI also reads `.claude/rules/**` and would load each instruction twice. Rejected: symlinks between the folders, because they need extra rights on Windows.

The hooks are registered in `.claude/settings.json` (Claude, Copilot) and `.codex/hooks.json` (Codex) and share the scripts in `.claude/hooks/`; see [ADR-0032](0032-hooks-share-one-set-of-scripts-for-all-three-agents.md).
