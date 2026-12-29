# Issue template

Title: the outcome for Jidoka, not the upstream news. "Route Codex Check to gpt-7-sol", not "OpenAI released gpt-7-sol".

Leave out a section that has nothing to say, except Acceptance criteria and Compatibility. State facts with their source; mark an assumption as one.

```markdown
**Kind:** break | outdated | lifted limitation | opportunity
**Agents:** Claude Code <from version>, Codex <from version>, Copilot CLI <from version>

## Why
What Jidoka does today, what changed upstream, and what a user gains or loses. Two to five sentences.

## Upstream change
- <fact> (<agent> <version>, <date>): <source URL>
Exact names, values, formats and limits the implementation needs, so nobody has to research them again. Include plan, platform and version limits.

## Current behavior in Jidoka
- `<path>` (`<symbol>`): <what it does now>
Checked on `develop` at <short sha>.

## Proposed change
What to change and the choice made, with the rejected alternative when there was a real one. Describe behavior and give the final values; leave the code to the implementer.

## Per agent and platform
| | Change |
| --- | --- |
| Claude Code | |
| Codex | |
| Copilot CLI | |
| Windows | <only when it differs from Linux> |

## Acceptance criteria
- [ ] <something a reviewer can observe or a test can check>
- [ ] Docs: <pages that change>
- [ ] `changelog.d` fragment, or why none is needed

## Compatibility
"No public contract changes", or each change to a command, option, file format or default, and what users must do.

## ADR
The ADR to add or supersede and the decision it records, or "none needed".

## Decision needed
Only on `needs-triage` issues: the question, the options and the recommendation.

## Out of scope
Related work this issue leaves alone, with issue numbers when they exist.

---
Found by the `agent-update-scan` skill.
```

The repository is public: use no private paths, account names or run content.
