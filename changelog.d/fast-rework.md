## Changed

- A `jidoka-fast` run now takes review follow-ups on its open pull request: Finish records `review` and `user` Findings, also on a done run whose pull request is still open, and `jidoka run rework` starts from Finish and returns to Build. Build fixes the Findings and goes straight back to Finish, whose pull request description says no review ran on the follow-up. `--to define` is refused in Fast, and Fast shares the Rework cap and decision rule with Full and Balanced. A follow-up that changes a public contract or is bigger than the original change still needs a new `jidoka-balanced` run.
- `jidoka-fast` Build and Finish now also need the `no-open-findings` gate.
- `jidoka-pr-watch` hands review comments on a `jidoka-fast` run to the run as Findings and can continue a done Fast run, like Full and Balanced runs; only a run without a mode is reported as needing a new run.
