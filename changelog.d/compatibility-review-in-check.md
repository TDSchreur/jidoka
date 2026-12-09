## Added

- Balanced and Full runs now run `jidoka-compat-review` in Check as the `compatibility` check, in parallel with the code review. Record an unapproved break as a Finding under `compatibility`; a break the user wants goes through a Rework to Define and becomes an approved break in the spec's Compatibility section. Leaving Check needs `jidoka run gate <id> checks-recorded pass --check compatibility`, so a run that is already in Check when you upgrade must record it too. Runs past Check are unaffected.
