---
status: accepted
---

# Subagents are judged by the stage their work started in

A response is counted in the stage the run was in when the log wrote it. A Build subagent that finishes just after `run advance` therefore has its last responses in Check, where it looked like a subagent on an unrelated model. Model routing now judges subagent usage only in the stage its piece of work started in: a usage row records the rest as `carried_over`, an optional field of the run record. Token totals and stage attribution do not change.

A piece of work starts with its first response: per turn in Codex, per coordinator prompt logged as its own user message to a subagent in Claude Code, per `user.message` to a subagent in Copilot CLI. A message queued while a Claude Code subagent is still working (mid-turn) starts no new work, because it is the same turn. Judging a reused subagent by its first response alone was rejected: it would hide a reused subagent on the wrong model, so new work restarts the judgement, and work handed over mid-turn stays with the earlier stage. Moving the carried-over tokens back to the earlier stage was rejected: it would change what each stage cost to fix how it is judged.

## Consequences

An off-route subagent is reported only in the stage it started in, also when it keeps working through later stages without new work being given to it. Work handed to a running subagent mid-turn, or in any other way the log does not mark, is not judged again. Stored usage without the field keeps its old verdict until it is collected again. Collecting a run again withdraws saved warnings its stored usage no longer supports, judged by that usage alone: a later routing change withdraws none; runs never collected again keep theirs.
