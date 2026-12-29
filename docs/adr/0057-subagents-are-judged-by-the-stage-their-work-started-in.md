---
status: accepted
---

# Subagents are judged by the stage their work started in

A response is counted in the stage the run was in when the log wrote it. A Build subagent that finishes just after `run advance` therefore has its last responses in Check, where it looked like a subagent on an unrelated model. Model routing now judges subagent usage only in the stage its piece of work started in: a usage row records the rest as `carried_over`, an optional field of the run record. Token totals and stage attribution do not change.

A piece of work starts with its first response: per turn in Codex, per coordinator prompt to a subagent in Claude Code, per `user.message` to a subagent in Copilot CLI. Moving the carried-over tokens back to the earlier stage was rejected: it would change what each stage cost to fix how it is judged.

## Consequences

An off-route subagent is reported only in the stage it started in, also when it keeps working through later stages without new work being given to it. An agent that hands a running subagent new work in a way the log does not mark is not judged again. Stored usage without the field keeps its old verdict until it is collected again, and warnings already saved are not removed.
