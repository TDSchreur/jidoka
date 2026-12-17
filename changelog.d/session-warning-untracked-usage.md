## Changed

- `jidoka run begin` now says in its session warning when the other run on the same agent session is unfinished: usage in that session cannot be split between runs, so the new run's tokens would not be tracked, and the other run should be finished or cleaned up first. `--json` gains an additive `session_runs` list (`id`, `title`, `stage`, `status`, `finished`) and the workspace procedure tells the agent to put this in its question to the user (#798).
