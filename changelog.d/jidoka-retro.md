## Added

- New skill `jidoka-retro`: `/jidoka-retro [run-id]` looks back over a run or agent session, finds where the agent struggled and proposes changes to your project that would prevent it, such as a check, a pointer or a review rule. It changes nothing until you choose. `jidoka-run-report` points to it for problems in your own project, and both skills now read session logs from the agent home the run recorded (#852).
