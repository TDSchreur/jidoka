---
status: accepted
---

# Dependabot updates are grouped and auto-merged, except Cargo majors

Dependabot ([`.github/dependabot.yml`](../../.github/dependabot.yml)) opened one pull request per dependency, and every one needed a manual merge. We decided to group and to auto-merge. Each weekly run opens one pull request for all GitHub Actions updates and one for all Cargo minor and patch updates; each Cargo major arrives as its own pull request, and the [`Dependabot auto-merge`](../../.github/workflows/dependabot-auto-merge.yml) workflow enables squash auto-merge on a Dependabot pull request to `develop` when the ecosystem is `github_actions`, or `cargo` and the highest update type in the group is `version-update:semver-minor` or `version-update:semver-patch`. The gate is an allow-list, so an update that Dependabot cannot classify is not merged. Cargo majors stay for a human. Auto-merge still waits for the required `ci-ok` check, so a failing update is never merged.

Updates to the toolchain pinned in [`rust-toolchain.toml`](../../rust-toolchain.toml) (ecosystem `rust-toolchain`) arrive the same way, but are never auto-merged: the allow-list does not include them. A new compiler can bring new Clippy errors, and it is the compiler that builds the releases, so a human decides when to move to it.

All three ecosystems use a `cooldown` of `default-days: 5`. A release is skipped until it is five days old, long enough for most yanked or hijacked releases to be found and pulled, and short enough that updates are not stale. Five days covers a weekend plus a working day. Security updates are not delayed by cooldown.

The workflow runs on `pull_request`, not `pull_request_target`, only for `dependabot[bot]`, with no permissions at the top and `contents: write` and `pull-requests: write` on the one job. Its actions are pinned to commit SHAs.

## Considered Options

- **Keep merging by hand.** Rejected: the updates are routine and the review adds little over `ci-ok`.
- **Auto-merge everything, majors too.** Rejected: majors change APIs and behavior, and a human should read them.
- **Auto-merge Actions only.** Rejected: leaves the larger share of the updates manual.
- **No cooldown.** Rejected: a malicious release would be merged within hours.

## Consequences

- The accepted risk is supply chain. A Cargo update runs crate build scripts and proc macros without review, on CI and on developer machines when `scripts/update-local.sh` rebuilds `develop`. Mitigations: the five-day cooldown, Cargo majors stay manual, `ci-ok` is required, and the `develop` to `master` release pull request is a later human checkpoint before a release is published.
- GitHub Actions updates auto-merge at every update type, majors included. The cooldown is the only supply-chain mitigation for them: `ci-ok` cannot catch a malicious action, and a pinned SHA only changes through a pull request that CI has run.
- Cargo semver treats a 0.x minor bump (for example 0.3 to 0.4) as breaking, but Dependabot classifies it as `semver-minor`, so it auto-merges. Accepted: `ci-ok` must still pass, and a malicious release is a risk at any update type, mitigated by the cooldown.
- Auto-merge needs "Allow auto-merge" enabled in the repository settings and `ci-ok` required by the ruleset. Without them the command fails and the pull request stays manual.
- Cargo majors are kept out of the group, so a major waiting for review never holds back the minor and patch updates.
