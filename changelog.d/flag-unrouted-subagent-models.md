## Fixed

- `jidoka run inspect` now reports subagents that ran on a model the stage's request does not list as a mismatch (or as "usage is partial" with partial usage), also when other subagents ran on the requested model. Before, it only noticed them when no subagent used the requested model.
