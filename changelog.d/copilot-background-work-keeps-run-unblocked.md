## Fixed

- A Copilot run no longer reports Finished while a background subagent or shell is still running. Background work is now recognized by the tool result ("Agent started in background", "command started in background" and "detached background"), not only by the `task` mode, so a `task` without a mode and agent-started async shells keep the run unblocked until they complete (#775).
