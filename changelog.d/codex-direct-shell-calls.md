## Fixed

- `jidoka run requests` gives Codex shell commands logged as direct calls (`exec_command`, `shell`, `local_shell_call` and similar) their own category instead of "reading, editing, analysis", and a subagent that drives a run this way is counted as its coordinator. A `jidoka` command in an argument list such as `["bash", "-lc", "..."]` now also ties its session to the run (#863).
