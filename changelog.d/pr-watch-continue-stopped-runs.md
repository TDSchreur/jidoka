## Added

- `jidoka-pr-watch` has a third opt-in, "continue stopped runs": with it on, a stopped (or done Full or Balanced) run that holds review Findings gets one fresh agent that continues it through the `jidoka` skill, once per set of open Findings; without it the watch says once that it does not continue runs. The watch itself still never resumes or reworks a run. A continuing sub-agent shares the watch's session, so per-run token figures can be inexact ([ADR-0046](../docs/adr/0046-pr-watch-continues-stopped-runs-only-on-opt-in.md)).
