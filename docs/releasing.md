# Releasing Jidoka

The [old project](https://github.com/TDSchreur/tds-factory) uses `develop` for daily work and its release branch for published code. This project follows the same flow, with `master` as its release branch.

1. Open ordinary pull requests against `develop` and squash-merge them after `ci-ok` passes. `develop` requires an up-to-date branch, so a pull request that falls behind after another one lands needs the base merged in and CI run again. Jidoka's agents do this themselves; for your own branches use the Update branch button on the pull request (the repository allows it).
2. When ready to release, note the newest release tag (`<last-tag>`, also the version on `master`) and the `origin/develop` commit you intend to ship (`<candidate-sha>`). Compute the version from `<last-tag>`, choosing one whose `v<version>` tag does not already exist, and update it in `Cargo.toml` and `Cargo.lock` on `develop` through a pull request that changes only those two files. Leave `changelog.d/` alone: the pending fragments (`git diff --name-only --diff-filter=AM <last-tag>..<candidate-sha> -- changelog.d`) stay recoverable if the release stops after the bump merges or publishing fails. Merge with `gh pr merge <number> --squash --match-head-commit <head-sha>`. If `develop` advances while that pull request is open, sync, recheck the version against the new fragments and wait for CI before merging. Record the version selection (`Version selection: auto`, `patch`, `minor` or `<version>`) in the bump commit message and pull request body. A fresh session resumes an already-bumped release (`develop` above `<last-tag>`, no tag yet) without bumping again, reading that line; if it cannot be recovered, ask before publishing.
3. Open a pull request from `develop` to `master`. Version, pending fragments and description must match the exact `origin/develop` commit that ships, including changes that landed after the bump merged or while this pull request is open. Once `ci-ok` passes, merge it with a merge commit so the branches retain their shared history, pinned to the candidate: `gh pr merge <number> --merge --match-head-commit <candidate-sha>`. If the head moved before or at merge, re-evaluate the release against the new candidate (bumping again if needed, then starting over from the fetch) and wait for `ci-ok` on the new head SHA before merging. When continuing an already-open release pull request, regenerate its title and body from the candidate first, so earlier commits are not missing. Merge only when version, fragments, title, body, head and `ci-ok` all match the same candidate. A release with only bump or prune commits since `master` is not eligible.
4. The release workflow runs from the resulting `master` commit, builds and tests Linux and Windows binaries, and creates the matching version tag and GitHub Release. Release runs do not interrupt one another; GitHub keeps at most one pending run, replacing an older pending run if another starts. Build artifacts expire after seven days. Check the release has both binaries, both checksums, and both installer scripts. For a transient failure before tag creation, rerun the workflow on `master`; if the tag already exists, investigate before retrying.
5. After publication and asset verification succeed, prune the shipped fragments through a pull request into `develop`. Remove only fragments present unchanged in the tag `v<version>`; keep fragments that landed later or changed since.

An explicit `patch`, `minor` or exact version request holds through resyncs and resumption; only an automatically chosen version is recomputed. If the updated candidate or the existing `develop` version conflicts with an explicit request, stop before publishing and explain the conflict.

Do not publish manually or push tags as a substitute for the release workflow. The installers need all release assets. A public one-line installer also requires the repository and release to be accessible to its users.

The release workflow uses the Rust version pinned in [rust-toolchain.toml](../rust-toolchain.toml), shared with local verification and CI. Dependabot proposes updates to it, which are merged by hand ([ADR-0061](adr/0061-dependabot-updates-are-grouped-and-auto-merged-except-cargo-majors.md)).

## Branch protection

The matching rules from the old project are captured in `.github/rulesets/`: `develop` requires a squash PR, signed commits, linear history, resolved review threads and a successful up-to-date `ci-ok`; `master` requires a merge-commit PR, signed commits, resolved review threads and `ci-ok`. Both prevent deletion and force pushes. Release tags cannot be updated or deleted except by the repository administrator. The [Dependabot auto-merge workflow](../.github/workflows/dependabot-auto-merge.yml) also needs the repository setting "Allow auto-merge" (Settings → General); see [ADR-0061](adr/0061-dependabot-updates-are-grouped-and-auto-merged-except-cargo-majors.md).

These rulesets are active on GitHub. If they need to be recreated, apply each file and verify the rules in GitHub:

```sh
gh api --method POST repos/TDSchreur/jidoka/rulesets --input .github/rulesets/develop.json
gh api --method POST repos/TDSchreur/jidoka/rulesets --input .github/rulesets/master.json
gh api --method POST repos/TDSchreur/jidoka/rulesets --input .github/rulesets/release-tags.json
```

## Clean Windows validation

Validate Windows installer changes on a fresh Windows x64 machine without the Visual C++ Redistributable. Confirm the packaged executable starts with `--version`, then run the installer with Windows PowerShell 5.1 and PowerShell 7. Use isolated user profiles to check interactive selection, `JIDOKA_AGENT`, installed skills, and PATH in the current and a new shell. Also check checksum rejection and startup failure reporting. The Windows CI runner includes development tools and does not replace this check.
