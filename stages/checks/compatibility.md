## Compatibility review

First run `jidoka run compat <id>`. When the project configures a contract-diff command, Jidoka runs it against the base commit and records the outcome; its output is evidence alongside `jidoka-compat-review`. Every break it reports that the spec's Compatibility section does not approve is a Finding under the `compatibility` check, one per break even when `jidoka-compat-review` reports it too. When the command itself failed without reporting a break, say so in the review instead. When it says no command is configured, carry on without it.

Use `jidoka-compat-review` with the base commit as the fixed point and the spec (the recorded spec or saved plan; pass a saved plan's absolute path as the spec source). Record every unapproved break it reports as a Finding under the `compatibility` check. Breaks the spec's Compatibility section approves are not Findings.

Never accept an unapproved break by dismissing or deferring it on your own judgment. Classify it `behavior` in the Rework. Either restore the contract in Build (for example keep the old name working as an alias), or, when the user wants the break, go to Define with `--decision "<the user's decision>"`. In Define, add the break to the spec's Compatibility section as an approved break, with what callers must do.
