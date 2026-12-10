---
status: accepted
---

# GitHub Enterprise Cloud hosts are recognised by name and skills ask Jidoka for the host

`jidoka-pr-watch` and `jidoka-pr-review` stopped on any origin that was not github.com or Azure, although the CLI already supported GitHub Enterprise through `git config jidoka.prProvider github` ([ADR-0025](0025-one-remote-parser-per-host-accepts-https-http-and-ssh-and-ignores-the-port.md)). We decided that host detection treats `*.ghe.com` (GitHub Enterprise Cloud with data residency, a domain only GitHub uses) as GitHub without any setting, that a self-hosted GitHub Enterprise Server still needs `jidoka.prProvider github`, and that the skills no longer parse origin themselves: they run `jidoka pr host --json` and pass its `host` to every `gh api` call as `--hostname`.

## Considered Options

- **Recognise any host that looks like GitHub** (`github.*`, `git.*`). Rejected: a Server host can have any name, so a guess is wrong sometimes, and a wrong guess sends a `gh` call to the wrong place. An explicit setting is the only reliable signal.
- **Probe the host (`gh auth status --hostname`, an API call).** Rejected: detection would need the network and a sign-in, and `jidoka pr open` and `jidoka doctor` read origin without either.
- **Keep detection in each skill.** Rejected: two skills and the CLI would each carry their own list of hosts, the drift that ADR-0025 removed for the CLI.
- **Make `GitHubRepo::from_remote` accept every GitHub host.** Rejected: the knowledge repo builds github.com web links from it, which would be wrong for another host.

## Consequences

- An origin on `*.ghe.com` works with `jidoka pr open`, `jidoka doctor` and the skills without a setting. Another unknown host is still refused until `jidoka.prProvider github` is set.
- `jidoka pr host [--json]` is a new, additive command. It prints `provider` `github` with `host`, `owner`, `repository` and `origin`, or `azure` with `organization`, `project`, `repository` and `origin`, and fails with a fix hint for an unknown host.
