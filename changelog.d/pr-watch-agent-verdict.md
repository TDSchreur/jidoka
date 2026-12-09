## Changed

- `jidoka-pr-watch` reads the `agent` verdict and `blocking_reason` from `jidoka run find` and reports once per run and set of open Findings whether the run needs continuing, waits for your decision or cannot be told, instead of repeating the same note every pass.
