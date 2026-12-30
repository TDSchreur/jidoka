## Fixed

- `jidoka run requests` gives the commands Claude Code runs from inside its `REPL` script tool their own category instead of "reading, editing, analysis". Workspace commands a script runs just before the run's first mark now count too, so a run can show one request more than before (#891).
