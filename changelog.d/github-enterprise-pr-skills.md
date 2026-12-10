## Added

- `jidoka pr host [--json]` prints the pull request host of origin: provider `github` with `host`, `owner` and `repository`, or `azure` with `organization`, `project` and `repository`. It exits 1 naming the problem when origin is missing, and with the fix (`git config jidoka.prProvider github`) for an unknown host.
- `*.ghe.com` origins (GitHub Enterprise Cloud with data residency) are recognised as GitHub without `jidoka.prProvider`; GitHub Enterprise Server still needs `git config jidoka.prProvider github` ([ADR-0052](../docs/adr/0052-github-enterprise-cloud-hosts-are-recognised-by-name-and-skills-ask-jidoka-for-the-host.md)).

## Changed

- `jidoka-pr-watch` and `jidoka-pr-review` detect the host with `jidoka pr host --json` and call `gh api` with `--hostname`, so they work on GitHub Enterprise as well as github.com and Azure DevOps.
