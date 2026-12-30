---
status: accepted
---

# Reading a run with stats or check does not claim its session

`run check` and `run stats` counted as a [session claim](../../GLOSSARY.md), so a session that analyzed an unfinished run added its own usage to that run and made its agent look active (issue #890). Both commands only read. We decided that neither claims a session, like `run inspect` ([ADR-0047](0047-observer-commands-do-not-count-as-a-runs-agent.md)). `run sync` keeps claiming because it changes the run.

## Considered Options

- **Tell the analysing skill to avoid the commands.** Rejected: it needs their output, and every other reader of a run has the same problem.
- **Make `run resume` a claim too, for continuing agents.** Rejected: `run advance` and `run update` already record the session of an agent that works on the run.

## Consequences

- A continuing agent that has only run `run check` or `run stats` is not counted until it records its session on the run or runs a claiming command such as `run update`. Its whole session then counts, including the earlier part inside the run's time.
- Stored usage that already includes an observer can stay too high for good. When a new reading finds fewer fresh tokens, the stored counts are kept and marked partial, and only a later reading with at least as many fresh tokens replaces them. A done run is normally not read again.
