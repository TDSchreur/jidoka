# Getting started with several repositories

A platform change often needs pull requests in several repositories. This guide gets you from nothing to a first change across them, using two skills that ship with Jidoka. They work the same with Claude, Codex and Copilot, on GitHub and Azure DevOps, on Linux and Windows. How groups behave is in [Changes across repositories](multi-repo.md).

## The knowledge repo

A **knowledge repo** is an ordinary repository, one per user, that holds:

- `platform/`: how the repositories relate, the list of repositories (name, host, remote, role, owner, default branch) and the environments.
- `changes/<name>.md`: one spec per cross-repo change.
- `learnings/` and `recipes/`: facts agents discovered, and how to do common changes.

It is optional; change groups work without it. It keeps no local checkout paths, because those differ per person and machine. They go in a per-user setting, `knowledge.json` in Jidoka's config folder (`~/.config/jidoka/`, or `$XDG_CONFIG_HOME/jidoka/` when set, on Linux, `%APPDATA%\jidoka\` on Windows), managed with `jidoka knowledge set <path>`, `jidoka knowledge checkout <name> <path>` and `jidoka knowledge show`. The setup skill runs them for you. [ADR-0015](adr/0015-knowledge-repo-is-a-per-user-setting-and-not-a-run.md) records why.

The knowledge repo is not worked through Jidoka runs. Agents pull with rebase, commit one note, and push directly to its default branch, because the updates are small and frequent.

## Steps

1. **Create the repository** on your host, empty, and clone it.
2. **Run `/jidoka-setup-knowledge-repo`.** It asks which repositories to include, where each is hosted and its remote, and where each is checked out, then writes the layout and pushes it.
3. **Start a change with `/jidoka-cross-repo-change`.** It reads `platform/`, writes `changes/<name>.md` and pushes it, finds the touched repositories with you, and asks you to start one ordinary run per repository, each in a fresh session in that checkout. It then creates the group with milestones and dependencies; group commands need the dashboard (`jidoka dashboard`) running, and the skill starts it when it is not. It never implements code across repositories itself.
4. **Keep the spec current** as pull requests open and milestones are confirmed, and close out with `jidoka group inspect <group-id>`.

## Self-learning

Agents record durable platform facts they discover in the knowledge repo: facts not already there, one per note, with date and source, never secrets or personal data. Unsure facts go in `learnings/` marked unverified. Once the knowledge repo is set, this applies to every run in any repository: `jidoka run next` shows a **Knowledge repo** section in Define (read the relevant knowledge first) and in Finish (record what the change taught you), with these rules. Without the setting, nothing changes.

## Spec links

`jidoka group create "<title>" --spec changes/<name>.md` turns a file of the knowledge repo into a web link from its `origin` and default branch (GitHub, and Azure DevOps including `visualstudio.com` and SSH remotes), so reviewers can open it. A knowledge repo on Forgejo has no web links yet ([ADR-0055](adr/0055-forgejo-is-a-pull-request-host-with-basic-support-through-fj.md)), and its files are refused with a message that says so. It refuses a file that is not committed and pushed. Any other `--spec` value (a URL or another local file) behaves as before.
