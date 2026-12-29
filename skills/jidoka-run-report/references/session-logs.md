# Agent session logs

Each agent keeps one log per session. A run may have been made with a different agent than the one you are running in, so find each log by its session id in the owning agent's folder. The folder moves when the agent's config variable is set, and on Windows `~` is the user profile folder. When the run's record has an entry for the agent under `agent_homes` (in `jidoka run inspect <id> --json`), use that folder instead of the default: it is where that run's agent kept its logs.

| Agent | Log, found by session id | Folder variable |
| --- | --- | --- |
| Claude Code | `~/.claude/projects/<project>/<id>.jsonl`, plus its sub-agents' logs in `<id>/subagents/` next to it | `CLAUDE_CONFIG_DIR` |
| Codex | `~/.codex/sessions/<year>/<month>/<day>/rollout-...<id>.jsonl`, or `rollout-...<id>.jsonl.zst` for an older log | `CODEX_HOME` |
| Copilot | `~/.copilot/session-state/<id>/events.jsonl`, which holds its sub-agents too | `COPILOT_HOME` |

Codex writes each sub-agent to a rollout file of its own, whose first line (`session_meta`) names the session it belongs to. Look for them in the day folders of the session.

Codex compresses older logs to `.jsonl.zst`. When both forms exist, read the plain `.jsonl`, as Jidoka does. Read a compressed log through a pipe, for example `zstd -dc <file> | grep <time>` when `zstd` is installed, and never write a decompressed copy next to the original: Jidoka would read that copy instead. If you cannot decompress it, say in the report that the log was not read.

Search the folder for a file or folder name containing the id; never search file contents of the whole tree. A log is the only way to see what the agent was doing at a given time, such as when a block began. If you are inside the run's own session you already have that history. Read the entries around that time, not the whole file.
