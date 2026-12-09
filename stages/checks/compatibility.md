## Compatibility review

First run `jidoka run compat <id>`. When the project configures a contract-diff command, Jidoka runs it against the base commit and records the outcome. Use its output as evidence. Report a command failure that yielded no break in the review. When no command is configured, carry on with the review skill.

Use `jidoka-compat-review` with the base commit as the fixed point. Pass the recorded spec source explicitly, including a tracker reference or the absolute path of a saved plan.

Reconcile the command output and the skill's report against that spec before recording Findings. Record one Finding under `compatibility` for each confirmed unapproved break, combining the evidence when both sources report the same break. Keep approved breaks and what callers must do in the review record for Finish.

Keep each confirmed unapproved break open and classify it `behavior`. Use a Rework to restore the contract in Build, or, when the user wants the break, return to Define with `--decision "<the user's decision>"`. In Define, add the break to the spec's Compatibility section as an approved break, with what callers must do.
