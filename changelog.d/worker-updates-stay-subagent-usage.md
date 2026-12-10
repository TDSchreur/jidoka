## Fixed

- A subagent whose own run commands only record worker progress (`jidoka run update` with `--finding-status <id>=fixed`, `--ticket-status`, `--ticket-report`, `--run-report` or `--activity`) stays subagent usage instead of moving to the Coordinator column. Other updates, such as a summary, spec, pull request, ticket list, routing or a dismissed Finding, still count as the run's coordinator (#776).
