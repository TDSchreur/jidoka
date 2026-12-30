---
status: accepted
---

# Observer commands do not count as a run's agent

> Partly superseded by [ADR-0064](0064-reading-a-run-with-stats-or-check-does-not-claim-its-session.md): `run check` and `run stats` no longer claim a session. The rest of this decision stands.

A pull request watch ([`jidoka-pr-watch`](../../skills/jidoka-pr-watch/SKILL.md)) hands a run review comments with `jidoka run update --finding review`, and the CLI appends the caller's `--session` and `--agent-home` to every update. That update counted as agent activity and attached the watch's session, which hid the original agent's stop, so `run find` reported the run `active` ([ADR-0045](0045-run-find-reports-whether-an-agent-is-working.md), issue #753). `run inspect` and `run update` also claimed the watch's session for the run by their command text.

We decided that an update that only records `review` Findings is an observer's, whatever session or agent home it carries: it does not stamp agent activity and does not record the session or agent home. `run inspect` and such an update no longer claim a session for a run ([session claim](../../GLOSSARY.md)). Any other update, an update whose options do not parse, and `run sync`, `check`, `stats` and `pr` commands behave as before. Such an update does not drive the run either, so a sub-agent that only hands Findings is not taken for a plan step agent.

## Considered Options

- **Let the watch pass no `--session`.** Rejected: the CLI adds it, and every other caller would need the same care.
- **Keep `run inspect` as a claim.** Rejected: it never changes the run, and the watch's session reads many runs.

## Consequences

- A session that only inspects a run, or only hands it review Findings, is not part of its token usage; a continuing agent claims the run through its own other commands or a recorded session.
- A run's `sessions` no longer lists a watch that handed it Findings.
