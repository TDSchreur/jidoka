## Check reviews

Run the `compatibility` check as described in the Compatibility review instructions from `run next`. It can run in parallel with `jidoka-code-review`.

Use `jidoka-security-review` on the same range as the code review when the change meaningfully affects a security boundary or sensitive data flow, such as authorization, or handling secrets or untrusted input across a boundary; a touched file or dependency alone is not sufficient. Otherwise skip it and say why. Honor an explicit user request for a security review. Follow Model routing when supplied for Check: it says which model and effort `jidoka-code-review`'s agents and `jidoka-compat-review` use.

Record Findings with `jidoka run update <id> --finding <check> <location|-> "<text>"`. Repeat `--finding` as needed, using a check name listed by `run next` or `security` for `jidoka-security-review`, and a file and line or `-` for the location. Jidoka records the reviewed commit.

- For compatibility, reconcile the configured contract-diff command and `jidoka-compat-review` against the supplied spec. Record one Finding under `compatibility` per confirmed unapproved break and combine overlapping evidence in that Finding. Keep approved breaks in the review record for Finish. Keep confirmed unapproved breaks open for Rework and classify them as `behavior`. Restore the contract in Build or return to Define with the user's decision to approve the break.
- For other issues, record what the checks reported, including issues you judge not worth fixing. Use `code-review` for Findings from the Standards and Spec reviews. Resolve Findings you will leave unfixed with `--finding-status <finding-id>=dismissed:<reason>` for an issue that is not real, or `<finding-id>=deferred:<reason>` for a real issue left unfixed on purpose. Give a reason in both cases.

Wait until every check you started in Check (for example both the Standards and Spec reviews of `jidoka-code-review`, the compatibility review, and a security review) has reported, and record all their findings, before starting a Rework. A check result that still arrives after the Rework started is recorded in Build (after a Rework to Define, once the run is back in Build) with `jidoka run update <id> --finding <check> <location|-> "<text>"`; it joins the current Rework in Build. The recorded Stage exit keeps the Findings and classifications from the time the Rework started. If the current Rework is Rework 3 classified `wording` (with no recorded decision for behavior fixes) and the late finding needs a behavior fix, leave it open for the next Check to seek the user's decision before fixing it.

When there are actionable findings, start a Rework with `jidoka run rework` with one classification for each open Finding (see Reworks); it goes to Build, or to Define when a Finding changes the spec. Back in Build, apply the workflow’s build approach, run appropriate checks and commit the fixes together with any new files. The coordinator checks small, clear fixes against the findings. For substantial or uncertain fixes, repeat a scoped `jidoka-code-review` from the previously reviewed commit, including the findings addressed; repeat a scoped `jidoka-compat-review` when the fixes touch a public contract; repeat the security review when those fixes meaningfully affect a security boundary or sensitive data flow, or the user requests it. Record how the fixes were checked and pin the new `HEAD`. Follow Reworks in these shared procedures.

When no actionable findings remain, record Check's gates; `jidoka run advance` refuses to leave Check until all three pass, and `no-actionable-findings` is refused while any Finding is open (see `jidoka run inspect`):

1. Record each completed check with `jidoka run gate <id> checks-recorded pass --check <name>`; use the names listed by `run next`.
2. Record `jidoka run gate <id> no-actionable-findings pass`.
3. On the clean, final reviewed commit, run `jidoka run gate <id> verified`; Jidoka runs the project's verification and records the result. If it fails, fix the cause in a new commit, record the checks again on that commit and run the gate again. Finish can reuse a pass while the checked code and relevant inputs remain unchanged.

Run the gate commands, `verified` last, and `jidoka run advance` as one shell command joined with `&&`, so recording them costs a single turn and a failing verification stops before `advance`.

Finish puts the review record in the pull request, so keep it short in the Check summary as well: each check that ran with its reviewed commit and outcome, the Reworks, the deferred Findings, and each skipped check with the reason.
