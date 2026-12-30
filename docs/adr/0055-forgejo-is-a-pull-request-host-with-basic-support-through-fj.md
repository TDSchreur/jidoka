---
status: accepted
---

# Forgejo is a pull request host with basic support through `fj`

Some of the maintainer's projects live on self-hosted Forgejo servers, where Jidoka could not open a pull request. ADR-0007 adds a host only when someone uses it, at the same level as the others, with an ADR when that cannot be done equally. We decided that Forgejo is a third pull request host with deliberately smaller support: Jidoka opens a run's pull request with forgejo-cli (`fj`) and reads its state and head, and nothing more. A Forgejo origin is recognised from `codeberg.org` or from `git config jidoka.prProvider forgejo`, as ADR-0052 asks for any host whose name proves nothing, with `jidoka.forgejoUrl` for a server whose web address differs from origin's host.

Supported: `jidoka pr open` creates the pull request, `jidoka pr host` and `jidoka doctor` know the host, and the run reads the pull request's state (from `fj pr view`) and head (from `git ls-remote` of `refs/pull/<n>/head`), so finishing, cleanup and the dashboard work. The CI gate is skipped automatically with the reason "CI is not supported on Forgejo", because the projects have no CI there. Not supported, and refused with a message that names this ADR: refreshing the description of an open pull request, finding a pull request opened by hand, replying to or resolving review comments, `jidoka-pr-watch`, `jidoka-pr-review` and knowledge repo web links. Forgejo is not an issue tracker; a Forgejo repository uses local Markdown tickets.

## Considered Options

- **Call the Forgejo REST API with a token.** Rejected: the crate has no HTTP client, and it would add a dependency and token handling that `gh` and `az` keep out of Jidoka.
- **`tea`, the Gitea CLI.** Rejected: Gitea and Forgejo drift apart, and `fj` is made for Forgejo.
- **Full parity with GitHub and Azure DevOps.** Rejected for now: `fj` 0.7 has no JSON output, cannot find a pull request by branch and has no API escape hatch, and the projects have no CI to watch. Each missing part can be added later when it is needed.

## Consequences

- `fj` prints plain text, so Jidoka reads the pull request number from `created pull request #<n>` and the state from `fj pr view`. When its output goes to a pipe, `fj` always writes English, which keeps this stable; a change in `fj`'s wording breaks it.
- A run on Forgejo never waits for CI, and a rework after the pull request is open pushes the branch but leaves the old description.
