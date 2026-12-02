---
status: accepted
---

# Hooks share one set of scripts for all three agents

The repository's hooks (deny edits in the main checkout, deny edits to `Cargo.lock`, `target/` and `third-party/`, run rustfmt after an edit, run the quick verification on stop) live once in `.claude/hooks/`. `.claude/settings.json` registers them for Claude Code and Copilot CLI, which reads that file; `.codex/hooks.json` registers the same scripts for Codex. Copilot maps its `edit`, `create` and `apply_patch` tools to the Claude matcher names `Edit` and `Write`, so the Claude matchers cover it. `tests/agent_config.rs` fails when the two lists differ.

The agents send different payloads. Claude sends `file_path`, Copilot sends `path` for edit and create, and Copilot and Codex send an `apply_patch` patch, in `tool_input` or `tool_input.command`, with relative paths. `.claude/hooks/hook-paths.sh` turns each form into a list of absolute paths, so the guards no longer silently allow Copilot and Codex edits. A denial writes its reason to stderr for Claude and Codex and as `permissionDecisionReason` on stdout, because Copilot shows the agent only that. The scripts stay POSIX shell without `jq`.

Commands use `bash "$(git rev-parse --show-toplevel)/.claude/hooks/<name>.sh"; exit $LASTEXITCODE`. Copilot runs the command with PowerShell on Windows, where `$CLAUDE_PROJECT_DIR` is empty, a crashing pre-tool hook denies every edit, and a native exit code other than 0 or 1 becomes 1 unless the command exits with `$LASTEXITCODE`; in sh and bash that variable is empty and `exit` keeps the script's status. This form needs Git Bash's `bash` on `PATH` before the WSL launcher, as the verification gates already do, and `.gitattributes` keeps the scripts at LF line endings, which Git Bash needs. The Windows side is reasoned, not yet run on Windows.

Codex on Windows runs a hook `command` with `cmd.exe /C` (`%COMSPEC%`), which cannot expand `$(...)` or `$LASTEXITCODE`. Every Codex hook therefore also has a `commandWindows` that hands off to bash: `bash -c "exec bash \"$(git rev-parse --show-toplevel)/.claude/hooks/<name>.sh\""`. This is reasoned from the Codex source, not yet run on Windows. `tests/agent_config.rs` requires a `commandWindows` naming the same script for each Codex hook.

Codex runs project hooks, and loads project config such as `.codex/config.toml`, only in a trusted project, after the user reviews and trusts the hooks in `/hooks`.

The Stop hook exits 1 on a failed verification for Claude and Codex, a non-blocking error shown to the user. Copilot ignores exit 1 and shows stderr only on exit 2, so the script exits 2 when the payload has `stop_reason`, which only Copilot sends.

Rejected: a copy of the scripts per agent, because the copies drift. Rejected: a `jidoka` subcommand that parses payloads, because the hooks must run in a clone without a built jidoka. Rejected: `$CLAUDE_PROJECT_DIR` in the commands, because it breaks Copilot on Windows.
