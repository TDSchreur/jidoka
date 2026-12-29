## Fixed

- `jidoka run requests` gives Codex shell commands logged as direct calls (`exec_command`, `shell`, `local_shell_call` and similar) their own category instead of "reading, editing, analysis", and a subagent that drives a run this way is counted as its coordinator (#863).
