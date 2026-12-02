---
name: jidoka-create-release
description: "Create a new release of this project end to end and unattended: pick the next version, bump it through a pull request into develop, open and merge the develop-to-master release pull request, watch the release workflow and verify the published assets. Use when the user asks to release, cut a release, publish a new version, ship a version or bump and release, even if they do not name the steps."
disable-model-invocation: true
argument-hint: "[patch|minor|<version>]"
---

# Create a release

Release the current `develop` following [docs/releasing.md](../../../docs/releasing.md). Read it first; this skill is the unattended way through the same steps.

Invoking this skill is the user's authorization to merge the version-bump pull request, the release pull request (which publishes) and the post-release fragment-pruning pull request. That overrides the usual rule that runs never merge. Publishing is a one-way door: the workflow tags and releases on merge, and tags cannot be moved. So check before the release pull request is merged, and stop instead of guessing when something is off.

Work from the main checkout (the first entry of `git worktree list --porcelain`) except where the bump run says to use its worktree. Never push tags, run `gh release create` or edit the release by hand: the workflow must do it, because it builds and tests both binaries first.

## 1. Check the starting point

```sh
git fetch origin --tags
git rev-parse origin/develop
gh run list --branch develop --limit 3
gh pr list --base master --head develop --state open
```

Stop and report when any of these hold:

- `develop` has nothing that `master` lacks: `git log --format=%s origin/master..origin/develop` is empty or has only release housekeeping subjects, `Release <version>: bump version` or `Release <version>: prune changelog fragments`.
- The CI run for the head commit of `origin/develop` failed. If it is still running, wait with `gh run watch <run-id> --exit-status`; do not release over a failure.
- A release pull request from `develop` to `master` is already open. Report it and ask whether to continue it instead of opening a second one.

The commit `origin/develop` points to is the candidate, `<candidate-sha>`. `<last-tag>` is the newest release tag, which is also the version in `origin/master`'s `Cargo.toml`. `develop` can move at any step below, so every time this skill says to re-evaluate, fetch again, take the new `origin/develop` as `<candidate-sha>`, check CI on it and redo step 2 against it. When that needs another bump, run step 3 and then re-evaluate again from the fetch, until no bump is needed; never carry on with a `<candidate-sha>` from before a bump.

### Resuming

A fresh session can find a release that was already started: `origin/develop`'s `Cargo.toml` version is above `<last-tag>`, `v<version>` does not exist yet, and the bump pull request is merged. Do not bump again. With no argument in this session, read the `Version selection:` line from the merged bump commit or pull request body (step 3); if it is missing or cannot be recovered, stop and ask the user before publishing instead of assuming `auto`. An argument given now is honored. Go to step 2 to confirm the version still fits, then continue at step 4. If a release pull request is open, continue it there: step 4 regenerates its title and body from the reconciled `<candidate-sha>` before anything is merged, whatever its description says now. The pending `changelog.d/` fragments are still on `develop`, because the bump pull request never touches them; the release notes come from them.

## 2. Choose the version

Compute the version from `<last-tag>`, not from `develop`'s `Cargo.toml`, which may already be bumped. `<version>` is used as is; `patch` or `minor` bumps `<last-tag>`. Remember an explicit argument (`patch`, `minor` or `<version>`) for the whole release: every re-evaluation and every resumption applies it again, and only a version chosen automatically is recomputed. Step 3 records the selection as `Version selection: auto`, `patch`, `minor` or `<version>`, so a fresh session can recover it. With no argument decide from what is shipping, because the project is on 0.x and a breaking change shows up as a minor bump:

- Minor: a `changelog.d/` fragment added or modified since the last tag that removes or renames a command, option or skill, or says what a user must now do (usually under `## Changed`), or a new user-visible feature under `## Added`.
- Patch: everything else.

Find the pending fragments with `git diff --name-only --diff-filter=AM <last-tag>..<candidate-sha> -- changelog.d` and read them from `<candidate-sha>`. The chosen `<version>` must be greater than `<last-tag>`, and `git ls-remote --tags origin v<version>` must show nothing; if the tag exists, stop.

Compare `<version>` with `origin/develop`'s `Cargo.toml` version (`<develop-version>`) and check for conflicts:

- Explicit request conflict: if the user passed `patch` or an exact patch version (same minor as `<last-tag>`) while a pending fragment requires a minor bump (a new user-visible feature under `## Added` or a breaking/user-action change), or if an exact version is not greater than `<last-tag>`, stop before publishing and explain the conflict. Never silently change an explicit argument.
- `<develop-version> == <version>`: already bumped (for example resuming an interrupted release); skip step 3 and keep going.
- `<develop-version> == <last-tag>`, or `<last-tag> < <develop-version> < <version>` (for example automatic selection upgraded a previously bumped patch to minor after a late feature landed): run step 3 to bump `Cargo.toml` and `Cargo.lock` to `<version>`.
- `<develop-version> > <version>`: stop before publishing and explain the mismatch instead of silently downgrading or bumping again.

State the version and the reason in one sentence and carry on; do not ask for approval of a routine choice.

## 3. Bump the version through a run

Repository changes go through jidoka, so start a Fast run on `develop`: `jidoka run begin "Release <version>: bump version" --agent <the agent you are running in: claude, codex or copilot> --mode jidoka-fast --base develop`, and work in its worktree.

1. Set `version` in `Cargo.toml` and run `cargo check` so `Cargo.lock` follows. Do not touch `changelog.d/`: the fragments stay on `develop` until the release is published (step 8), so they are not lost when the release stops after this pull request merges or publishing fails. The diff must touch only the version in `Cargo.toml` and `Cargo.lock`; if it touches more, find out why before going on.
2. Run `scripts/verify.sh --quick`. No changelog fragment and no ADR is needed for a version bump; say so in the pull request.
3. Commit as `Release <version>: bump version` with a body line `Version selection: <auto|patch|minor|<version>>`, and put the same line in the pull request body. Then take the run through its Finish stage as the run's instructions say (they cover `jidoka pr open`) until the pull request is open and `jidoka pr wait <run-id>` reports `passed`.
4. Merge it with a squash once `ci-ok` passes, pinned to the head you checked: `gh pr merge <number> --squash --match-head-commit <head-sha>`. When `develop` moved and the branch is behind, use `jidoka pr sync <run-id>`, then redo step 2 against the new `origin/develop` before waiting for CI: stop if an explicit argument conflicts; if automatic selection now requires a higher version (for example a patch becomes a minor), update `Cargo.toml` and `Cargo.lock`, run `scripts/verify.sh --quick` and push, and update the version in the commit and pull request title. Then watch CI with `jidoka pr wait <run-id>` and confirm the pull request diff is still only the version in `Cargo.toml` and `Cargo.lock`. If the merge is refused because the head moved, sync, re-evaluate and wait for CI on the new head before merging.
5. Run `jidoka run cleanup <run-id>` from the main checkout and `git pull --ff-only` on `develop`.

## 4. Open the release pull request

Fetch again first and take the new `origin/develop` as `<candidate-sha>`. Fragments, version and description must match that exact `<candidate-sha>`, including anything that landed after the bump pull request merged: re-evaluate step 2 against `<candidate-sha>`. If re-evaluation stops on a conflict, stop; if automatic selection now requires a higher version than `<candidate-sha>`'s `Cargo.toml`, run step 3 to bump again, then restart this step's evaluation from the fetch (new `<candidate-sha>`, CI, step 2) before opening or updating the pull request. Write the description with the `jidoka-pr` skill if it is available, in this shape:

```markdown
## Release <version>

Merges `develop` into `master` (merge commit) to publish v<version>.

## Changes

<one bullet per commit from: git log --first-parent --format='- %s' origin/master..<candidate-sha>>

## Notes for users

<only when a fragment tells users to act, for example restart the dashboard; otherwise leave the section out>

## Merge danger

One-way door: the release workflow tags and publishes on merge, and tags cannot be moved. The version bump (#<number>) is already on `develop`, and the `v<version>` tag does not exist yet.
```

Save the description to a file in the scratchpad or a temporary directory and open it with `gh pr create --base master --head develop --title "Release <version>" --body-file <file>`. If a release pull request is already open (resuming), do not reuse its description: regenerate the title and body from `<candidate-sha>` and apply them with `gh pr edit <number> --title "Release <version>" --body-file <file>`, so commits that landed earlier are in `## Changes` and `## Notes for users`. Do not delete the `develop` branch at any point. While the pull request is open, `develop` can still move and the pull request follows it; step 5 checks that before merging.

## 5. Merge it

Wait for `ci-ok` with `gh pr checks <number> --watch`; if it says no checks are reported yet, wait a few seconds and run it again. If checks fail, read the failing logs and report them; `develop` must be fixed through its own run, then start again at step 1. Do not fix it inside the release.

Immediately before merging, fetch and compare `origin/develop` with `<candidate-sha>` and the pull request's `headRefOid`. If `develop` moved, take the new `origin/develop` as `<candidate-sha>` and re-evaluate step 2 (version, pending fragments, description): stop on any conflict with an explicit version argument; if automatic selection now requires a higher version, run step 3 to bump `develop`, then restart from the fetch in step 4 (new `<candidate-sha>`, CI, step 2) instead of merging. Then regenerate and apply the pull request title and body (`gh pr edit <number> --title "Release <version>" --body-file <file>`), and wait for `ci-ok` on the new head SHA (`gh pr checks <number> --watch`). Merge only when the version, pending fragments, title, body, `headRefOid` and `ci-ok` all refer to the same `<candidate-sha>`.

Re-check `git ls-remote --tags origin v<version>` is still empty, then merge with a merge commit so the branches keep their shared history, pinned to the candidate: `gh pr merge <number> --merge --match-head-commit <candidate-sha>`. If it is refused because the head moved, go back to the re-evaluation above. Never squash or rebase this pull request, and never pass `--delete-branch`.

## 6. Watch the release workflow

Take the merge commit with `gh pr view <number> --json mergeCommit --jq .mergeCommit.oid`. The run for it can take a few seconds to appear, and an older release run would be the wrong one, so poll until `gh run list --workflow release.yml --branch master --commit <sha> --limit 1` shows a run, then:

```sh
gh run watch <run-id> --exit-status
```

On failure read the failed logs (`gh run view <run-id> --log-failed`) and check whether the tag exists (`git ls-remote --tags origin v<version>`).

- Tag absent and the failure looks transient (runner or network problem): `gh run rerun <run-id> --failed`, once. Report the second failure instead of retrying again.
- Tag present: stop and report. A half-published release needs the user's decision.

## 7. Verify the release

`gh release view v<version> --json tagName,targetCommitish,assets --jq '.assets[].name'` must list all six assets: `jidoka-linux-x86_64`, `jidoka-linux-x86_64.sha256`, `jidoka-windows-x86_64.exe`, `jidoka-windows-x86_64.exe.sha256`, `install.sh` and `install.ps1`. Report any missing one as a failed release rather than a finished one.

## 8. Prune the shipped fragments

Only now, after the release is published and its assets verified, fetch `origin --tags` and remove the fragments the release shipped. A fragment is shipped when it exists in the tag `v<version>`, still exists on `origin/develop`, and has identical content in both: list `git ls-tree -r --name-only v<version> -- changelog.d`, check `git cat-file -e "origin/develop:<file>"`, and compare with `git diff --quiet v<version> origin/develop -- "<file>"`. Remove only those; keep fragments that landed after the tag or changed since it. Do this through a Fast run on `develop` named `Release <version>: prune changelog fragments` (no fragment or ADR needed), pull request diff limited to those deletions, merged with `gh pr merge <number> --squash --match-head-commit <head-sha>` once `ci-ok` passes. If `develop` moves before merge, sync with `jidoka pr sync <run-id>`, re-check each deleted file against `v<version>` and `origin/develop` (restoring any that changed since `v<version>`), verify, push and wait for CI again. If nothing is left to prune, skip this step. If an earlier step stopped the release, do not prune: the fragments are the notes for the retry.

## Report

End with the version and why it was chosen, links to the bump pull request, the release pull request, the workflow run and the release, and the asset check. If a step stopped the release, say which step, why, and what is already done (for example "bump merged, release pull request still open"), so the user can continue from there. Suggest `JIDOKA_AGENT=all scripts/update-local.sh` to update the local install; do not run it unasked.
