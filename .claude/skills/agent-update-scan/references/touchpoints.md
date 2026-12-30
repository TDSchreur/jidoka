# Where Jidoka depends on its agents

A map for judging whether an upstream change matters. It names files and symbols, not values: read the current values from the code. The ADRs are in `docs/adr/` and explain why something is the way it is.

| Theme | What Jidoka relies on | Where | ADRs |
| --- | --- | --- | --- |
| Default models | A model and effort per stage and agent, plus a `complex` option. Claude uses aliases, Codex and Copilot exact IDs. Copilot may list several models in order. | `src/routing/policy.rs` (starter policies), `docs/model-routing.md` | 0009, 0017, 0018, 0031, 0041, 0062 |
| Model and effort names | Accepted Claude aliases, Copilot effort levels, matching an alias to a logged ID, the Codex approval-review model | `src/routing.rs`, `src/doctor/routing.rs` | 0031 |
| Prices | Price per model for input, cache read, cache write, output and long context | `src/usage/cost.rs` (`PRICES`), `src/usage/token_usage.rs` | 0022, 0035 |
| Starting subagents | Claude: Agent tool `model` and `effort`. Codex: `spawn_agent` `model`, `reasoning_effort` and `fork_turns`. Copilot: `task` tool `model` and `reasoning_effort`. | `.agents/skills/jidoka-procedures/chunks/` (`model-routing.md`, `routing-*.md`, `stage-routing.md`), `stages/` in the repository root, `src/run/next.rs` | 0040 |
| Doctor checks | Minimum Claude Code version; everything that can override a subagent's model or effort (settings, environment variables, custom agent files); Codex's cached model catalog | `src/doctor/routing.rs`, `docs/doctor.md` | 0020 |
| Session logs | Location, file name, extension and compression of each agent's logs, and their JSON format: tokens, cache lifetime, model, effort, subagent marker, compaction, usage limits | `src/usage/agent_logs.rs`, `src/usage/agent_logs/` | 0035, 0056 |
| Shell and skill calls in logs | Names of the shell tools (only Bash is known; Claude Code and Copilot CLI also have a PowerShell tool on Windows) and skill tools, and their argument shapes, used to categorize requests and tie sessions to runs | `src/usage/shell_commands.rs`, `src/usage/request_logs.rs`, `src/usage/session_attribution.rs` | 0047 |
| Waiting and blocked detection | Question tools, end-of-turn events, background subagents, some literal English result strings | `src/usage/attention.rs` | 0002, 0023, 0045 |
| Home folders and session IDs | `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `COPILOT_HOME` and each agent's session ID variable | `src/agent.rs`, `src/run/begin.rs` | 0016, 0021 |
| Skills | The `skills` folder in each home, frontmatter rules, how the model gets to see a skill's description, how to turn off automatic invocation | `src/install.rs`, `build.rs`, `skills/`, `tests/agent_config.rs` | 0005, 0033 |
| Instruction files | Which files each agent loads, scoping and size limits | `skills/jidoka-awesome-copilot/references/target-layout.md`, `AGENTS.md` | 0033, 0034 |
| Hooks | Events, input fields, how a hook denies or continues, Windows commands | `.claude/hooks/`, `.claude/settings.json`, `.codex/hooks.json` | 0032 |
| MCP | Configuration files and built-in servers | `.mcp.json`, `.codex/config.toml`, `docs/mcp-servers.md` | |
| Permissions | Codex `prefix_rule` approvals | `.agents/skills/jidoka-procedures/chunks/codex-approvals.md` | |
| Sessions and loops | Fresh-session commands, headless commands, recurring prompts | `src/run/begin.rs`, `skills/jidoka-pr-watch/SKILL.md` | |

## Limitations worth rechecking

Jidoka assumes these and works around them. They are its beliefs, not checked facts: one that was lifted, or was never true, is a candidate.

- Claude Code: the Agent tool takes model aliases only, not exact IDs.
- Codex: no documented way to check a subagent model override; the model catalog is an internal cache file; no path-scoped instruction files; a finished coordinator is not woken by its subagents; the log does not say how long cache writes are kept.
- Copilot CLI: an unknown or unavailable model silently runs on the session's model; model availability cannot be checked up front; no usage-limit event in the log; instructions are loaded twice; Stop hooks that exit with code 1 are ignored.
- Codex and Copilot CLI: the first version that supports a model and effort per subagent is unknown, so doctor skips that check.
- Prices with more tiers than `PRICES` can hold are recorded at one tier.
