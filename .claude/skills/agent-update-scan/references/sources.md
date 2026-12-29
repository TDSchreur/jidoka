# Sources

Prefer these primary sources over blogs and web search. If a page moved, find it through the vendor's `llms.txt` and mention the new address in the report. Record a source you could not read under "Not checked"; do not fill the gap from memory, because model knowledge is older than the releases being scanned.

## Releases

List the stable releases, then save each one's notes to a file:

```sh
gh release list -R <repo> --exclude-pre-releases --limit 60 --json tagName,publishedAt
gh release view <tag> -R <repo> --json tagName,publishedAt,body
```

| Agent | `<repo>` | Notes |
| --- | --- | --- |
| Claude Code | `anthropics/claude-code` | Often several releases a week; raise `--limit` for a long window. |
| Codex | `openai/codex` | Tags look like `rust-v0.180.0`. Do not page through `gh api .../releases`: the many alpha releases make it time out. "New Features" and "Bug Fixes" are the summary, but real breaks have appeared only in the pull request list below them, so screen that list too. |
| Copilot CLI | `github/copilot-cli` | |

## Vendor source

Codex is open source. `https://github.com/openai/codex/blob/<tag>/codex-rs/...` settles what the documentation leaves open, such as which setting wins.

Copilot CLI is closed, but `https://github.com/github/copilot-sdk/blob/main/docs/features/streaming-events.md` describes the events that also appear in its session log.

## Documentation

These return Markdown, so `curl -sL` is enough. Save large pages to a file and read the relevant sections.

| Topic | Claude Code | Codex | Copilot CLI |
| --- | --- | --- | --- |
| Index | `https://code.claude.com/docs/llms.txt` | `https://learn.chatgpt.com/docs/llms.txt` | `https://docs.github.com/api/article/body?pathname=<path>` returns any docs.github.com page as Markdown |
| Models | `https://platform.claude.com/docs/en/about-claude/models/overview.md`, `https://code.claude.com/docs/en/model-config.md` | `https://learn.chatgpt.com/docs/models.md`, `https://developers.openai.com/api/docs/models.md` | `<path>` = `/en/copilot/reference/ai-models/supported-models` |
| Prices | `https://platform.claude.com/docs/en/about-claude/pricing.md` | `https://developers.openai.com/api/docs/pricing.md`, usage limits per plan: `https://learn.chatgpt.com/docs/pricing.md` | `<path>` = `/en/copilot/reference/copilot-billing/models-and-pricing` |
| Retirements | `https://platform.claude.com/docs/en/about-claude/model-deprecations.md` | `https://developers.openai.com/api/docs/deprecations.md` | the supported-models page |
| Subagents | `https://code.claude.com/docs/en/sub-agents.md` | `https://learn.chatgpt.com/docs/agent-configuration/subagents.md` | the CLI reference |
| Hooks | `https://code.claude.com/docs/en/hooks.md` | `https://learn.chatgpt.com/docs/hooks.md` | the hooks page, linked from the CLI reference |
| Skills | `https://code.claude.com/docs/en/skills.md` | `https://learn.chatgpt.com/docs/build-skills.md` | the CLI reference |
| Commands and flags | `claude --help` | `codex --help`, `codex features list` | `copilot --help`, `<path>` = `/en/copilot/reference/copilot-cli-reference/cli-command-reference` |

The Copilot supported-models page is mostly inline SVG. Strip the tags but keep the `aria-label` values, which say whether a plan includes a model. Its footnotes and its retirement table matter as much as the main table: a model can still be listed there as generally available after it was retired for most plans.

GitHub announces Copilot model changes at `https://github.blog/changelog/label/copilot/`, which has the dates and the plan limits.

A model being listed does not mean everyone has it. Look for limits by plan, organization policy, minimum CLI version and region, because Jidoka's defaults reach every user.
