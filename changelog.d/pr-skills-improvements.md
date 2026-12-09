## Added

- `jidoka-pr-watch` has a fourth opt-in, "fix CI": it fixes a failing check that the pull request caused, on pull requests no run owns or a done run owns, verifies, commits and pushes. Failures that also fail on the base branch, flaky or infrastructure failures, and ones that need secrets or CI configuration changes are reported instead. Unfinished runs keep handling CI themselves ([ADR-0048](../docs/adr/0048-pr-watch-fixes-ci-only-on-opt-in.md)).
- `jidoka-pr-watch` asks the reviewers to look again after it pushes review fixes: a review re-request on GitHub, one comment that mentions them on Azure DevOps. It does not do this on a pull request a run owns.
- `jidoka-pr-review` re-reviews a pull request you reviewed before: it reviews only the commits since your last review and drafts a reply for each of your open threads, resolving the ones that were addressed once you approve.
- `jidoka-pr-review` writes in a plain tone, without jokes, when you ask for it. The dry tone stays the default.
- `jidoka-pr` refreshes the description of an open pull request: it reads the current description, keeps what a person wrote and the template's sections, and updates the summary visual, Evidence, Merge Danger and Review.

## Changed

- `jidoka-pr-review` runs `jidoka-code-review` on the pull request in a temporary worktree, and `jidoka-security-review` when the change touches security-sensitive code, then checks every finding before it reaches the draft. Its own checklist is now only the fallback when those skills are not installed.
- `jidoka-pr-review` checks each inline comment's line against the diff before showing the draft and moves comments that cannot be placed inline into the summary, with their file and line.
