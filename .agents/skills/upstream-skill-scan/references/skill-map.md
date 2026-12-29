# Skill map

Which upstream folder each of our skills came from, and where ours differs on purpose. `skills/README.md` describes the adaptations in more detail and holds the pinned commits; when the two disagree, that file wins.

Upstream paths are below `skills/` in mattpocock/skills. Ours are below `skills/`, except `jidoka-triage`, which is in `.agents/skills/`.

| Ours | Upstream | Different on purpose |
| --- | --- | --- |
| `jidoka-grilling` | `productivity/grilling` | |
| `jidoka-grill-with-docs` | `engineering/grill-with-docs` | Asks about breaking changes |
| `jidoka-domain-modeling` | `engineering/domain-modeling` | Keeps ADR status and superseded ADRs; writes `proposed` ADRs when the reason is unknown; longer list of what qualifies |
| `jidoka-codebase-design` | `engineering/codebase-design` | |
| `jidoka-improve-architecture` | `engineering/improve-codebase-architecture` | Markdown report in the chat instead of HTML; files the chosen candidate as a spec |
| `jidoka-to-spec` | `engineering/to-spec` | Compatibility section |
| `jidoka-to-tickets` | `engineering/to-tickets` | A calling workflow can waive approval; Azure Boards |
| `jidoka-implement` | `engineering/implement-spec` | One ticket at a time in the run's worktree; no parallel implementers, draft pull request or review of its own |
| `jidoka-tdd` | `engineering/tdd` | A calling workflow can waive approval of the seams |
| `jidoka-code-review` | `engineering/code-review` | Smells need a concrete harm; shared `standards-checklist.md`; cross-platform and `Skill check:` checks; model routing |
| `jidoka-pr` | `engineering/pr` | Review section, breaking changes, refresh of an open pull request |
| `jidoka-setup` | `engineering/setup-matt-pocock-skills` | Writes to the uncommitted `.jidoka/`; Azure Boards; verification commands; no GitLab |
| `jidoka-triage` | `engineering/triage` | |
| `jidoka-retro` | `engineering/retro` | Reads a Jidoka run record too; no `writing-for-agents`; standards are not only for the reviewer; offers a run or an issue |
| `diagnosing-bugs` | `engineering/diagnosing-bugs` | Not bundled |

Also relevant without being a copy:

- `jidoka-compat-review` is our own, but shares its fixed point, diff and spec steps with `jidoka-code-review`. A change to those steps in `engineering/code-review` applies to both.
- `engineering/implement`: compare with the self-review and test steps of `jidoka-implement-fast` and `jidoka-implement-balanced`.
- `engineering/ask-matt`: shows how upstream chains its skills. Only useful to understand a change elsewhere.

Not supported here, so changes to these do not apply: GitLab ([ADR-0007](../../../../docs/adr/0007-gitlab-is-not-a-supported-issue-tracker.md)), macOS ([ADR-0008](../../../../docs/adr/0008-linux-and-windows-are-supported-equally-macos-is-not.md)), the `/wayfinder` tracker commands, and upstream's own docs site, plugin packaging and release scripts.
