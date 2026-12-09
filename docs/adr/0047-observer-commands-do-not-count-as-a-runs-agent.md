---
status: accepted
---

# Observer commands do not count as a run's agent

A pull request watch ([`jidoka-pr-watch`](../../skills/jidoka-pr-watch/SKILL.md)) reads a run with `jidoka run inspect` and hands it review comments with `jidoka run update --finding review`. The CLI appends the caller's own `--session` and `--agent-home` to every update, so that update was stamped as agent activity and attached the watch's session to the run. The original agent's `Finished` signal then looked older than the run's last agent activity, and the watch's own mid-turn session had no stop signal, so a run the dashboard had blocked as `agent_stopped` was resumed and `run find` reported it `active` ([ADR-0045](0045-run-find-reports-whether-an-agent-is-working.md), issue #753). `run inspect` and `run update` also claimed the watch's session for the run by their command text, so its activity and tokens counted for the run.

We decided that an update that only records `review` Findings is an observer's, whatever session or agent home it carries: it does not stamp agent activity and does not record the session or agent home. `run inspect` and such an update no longer claim a session for a run ([session claim](../../GLOSSARY.md)). Any other update, an update whose options do not parse, and `run sync`, `check`, `stats` and `pr` commands behave as before. Such an update does not drive the run either, so a sub-agent that only hands Findings is not taken for a plan step agent.

## Considered Options

- **Let the watch pass no `--session`.** Rejected: the CLI adds it, and every other caller would need the same care.
- **Keep `run inspect` as a claim.** Rejected: it never changes the run, and the watch's session reads many runs.

## Consequences

- A session that only inspects a run, or only hands it review Findings, is not part of its token usage; a continuing agent claims the run through its own other commands or a recorded session.
- A run's `sessions` no longer lists a watch that handed it Findings.
