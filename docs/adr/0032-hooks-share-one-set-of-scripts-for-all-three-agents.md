---
status: accepted
---

# Hooks share one set of scripts for all three agents

The repository's hooks (deny edits in the main checkout, deny edits to `Cargo.lock`, `target/` and `third-party/`, run rustfmt after an edit, run the quick verification on stop) live once in `.claude/hooks/`. `.claude/settings.json` registers them for Claude Code and Copilot CLI, which reads that file; `.codex/hooks.json` registers the same scripts for Codex. `tests/agent_hooks.rs` fails when the two lists differ.

The agents send different payloads. Claude sends `file_path`, Copilot sends `path` for edit and create, and Copilot and Codex send an `apply_patch` patch, in `tool_input` or `tool_input.command`, with relative paths. `.claude/hooks/hook-paths.sh` turns each form into a list of absolute paths, so the guards no longer silently allow Copilot and Codex edits. A denial writes its reason to stderr for Claude and Codex and as `permissionDecisionReason` on stdout, because Copilot shows the agent only that. The scripts stay POSIX shell without `jq`.

Commands use `bash "$(git rev-parse --show-toplevel)/.claude/hooks/<name>.sh"`. Copilot runs the command with PowerShell on Windows, where `$CLAUDE_PROJECT_DIR` is empty and a crashing pre-tool hook denies every edit. This form means the same in sh, bash and PowerShell, and needs Git Bash's `bash` on `PATH` as the verification gates already do.

The Stop hook exits 1 on a failed verification for Claude and Codex, a non-blocking error shown to the user. Copilot ignores exit 1 and shows stderr only on exit 2, so the script exits 2 when the payload has `stop_reason`, which only Copilot sends.

Rejected: a copy of the scripts per agent, because the copies drift. Rejected: a `jidoka` subcommand that parses payloads, because the hooks must run in a clone without a built jidoka. Rejected: `$CLAUDE_PROJECT_DIR` in the commands, because it breaks Copilot on Windows.
