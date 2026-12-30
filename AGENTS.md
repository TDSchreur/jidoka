# Project instructions

The old project means [TDSchreur/tds-factory](https://github.com/TDSchreur/tds-factory).

Pull requests target `develop`; release pull requests merge `develop` into `master` ([release guide](docs/releasing.md)).

## Always work through jidoka

Every change (features, fixes, docs, skills, scripts, config) goes through the `jidoka` skill. Start with `jidoka` (or continue the run when given a run ID) and let it pick the workflow.

- Small changes use `jidoka-fast`, never no jidoka.
- Do not edit, commit or open a pull request outside a jidoka run, not even for typos or changelog-only edits.
- Skip jidoka only when the user explicitly says so in this conversation.
- Pure questions and read-only investigation need no run.

## Rust

- Write idiomatic, safe Rust; avoid `unsafe` without clear need.
- Follow the binding [CODING_STANDARDS.md](CODING_STANDARDS.md) and the [Rust skill](.agents/skills/rust/SKILL.md); no abstractions without concrete benefit.
- Handle errors with useful context, especially at user-facing and I/O boundaries.
- Follow the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/).

## Development principles

- Prefer straightforward code a junior developer can understand; follow existing conventions; keep changes proportional.
- Add dependencies only for a real need.
- Breaking changes are acceptable on 0.x: no compatibility layers or migrations; mention them in the changelog fragment.
- No TDD. Write only the minimum tests for new or fixed behavior; none for exploratory work.
- Consider moving a deterministic step a skill repeats every run into the `jidoka` CLI. Do not wrap `gh`, `az` or `git`.

## Parity rules

GitHub and Azure DevOps, Claude, Codex and Copilot, and Linux and Windows get equal support; macOS is unsupported ([ADR-0008](docs/adr/0008-linux-and-windows-are-supported-equally-macos-is-not.md)). When one side cannot be supported, discuss it with the user and record an ADR first.

## Architecture decision records

Record decisions in `docs/adr/` ([ADR-FORMAT.md](skills/jidoka-domain-modeling/ADR-FORMAT.md)) in the same pull request. Write one for a real trade-off that is hard to reverse or surprising: a format or contract change (data folder, dashboard API, tokens, run record); removing a command, feature, tracker or option; an arbitrary-looking cap, default or routing choice; overwriting or deleting user files; a breaking change users must act on. Skip routine or easy-to-reverse changes. If the reason is unknown, use status `proposed` and ask the user. Name the ADR (or "none needed") in the pull request.

## Shipped skills are project-agnostic

Skills that `jidoka install` bundles (listed in `build.rs`) must not name this repository's scripts, branches, tools or conventions, such as `scripts/verify.sh` or `develop`; put those in `AGENTS.md`, the README or `.github/instructions/`. Search changed bundled skills for such names before opening a pull request; `src/install.rs` tests enforce this.

## Scoped guides

Read the relevant guide. Scoped instructions live only in `.github/instructions/` (not `.claude/rules/`) and are listed here:

- [Reliable tests](.github/instructions/reliable-tests.instructions.md): time, state, files, ports, processes.
- [External tools](.github/instructions/external-tools.instructions.md): starting `az`, `gh`, `git`; must work on Windows.
- [Skill authoring](.github/instructions/agent-skills.instructions.md)
- [Dashboard accessibility](.github/instructions/accessibility.instructions.md)
- [Shell](.github/instructions/shell.instructions.md) and [PowerShell](.github/instructions/powershell.instructions.md) scripts
- [Docs and changelog](.github/instructions/update-docs-on-code-change.instructions.md): code changes needing a `changelog.d` fragment.
- [Markdown](.github/instructions/markdown.instructions.md)
- [GitHub Actions](.github/instructions/github-actions-ci-cd-best-practices.instructions.md): review security with the [github-actions-hardening skill](skills/github-actions-hardening/SKILL.md).

## Project agent configuration

Mirrored ([ADR-0033](docs/adr/0033-project-agent-configuration-lives-in-mirrored-folders.md), [ADR-0034](docs/adr/0034-claude-md-imports-agents-md-and-copilot-reads-it-twice.md)):

- Skills: `.agents/skills/` is canonical; `.claude/skills/` copies it (`rust`: pointer).
- Reviewer agents: `.claude/agents/*.md` and `.codex/agents/*.toml` match.
- Hooks: `.claude/settings.json` and `.codex/hooks.json` register the same `.claude/hooks/` scripts (Codex ones need `commandWindows`); run `cargo test --test agent_hooks`.
- MCP servers: `.mcp.json` and `.codex/config.toml` list the same servers.
- Then run `cargo test --test agent_config`.

## Commands

- Format: `cargo fmt --check`
- Lint: `cargo clippy --all-targets -- -D warnings`
- Test: `cargo test`
- Dashboard browser tests: `python3 tests/dashboard-<name>.py` for each `tests/dashboard-*.py` (needs `python3` and Chromium or Chrome)
- Try the built binary by hand without touching real run data: `scripts/try-local.sh sh -c 'jidoka run start demo --agent claude'` (temporary home, repository and dashboard)

Run `scripts/verify.sh --quick` while iterating and when finishing a ticket; run `scripts/verify.sh` (same as CI) before opening a pull request. Install missing tools; only browser tests may be skipped (WSL2, `JIDOKA_SKIP_BROWSER_TESTS=1`), and the pull request must say so.

Run `/jidoka-setup` once per clone to write the uncommitted `.jidoka/jidoka.toml` ([ADR-0029](docs/adr/0029-jidoka-setup-lives-in-a-folder-that-git-never-sees.md)): `command = ["bash", "scripts/verify.sh"]` for `verified`, `ticket = ["bash", "scripts/verify.sh", "--quick"]` for `tickets-verified`. On Windows, Git Bash's `bash` must precede the WSL launcher in `PATH`.

After a merge, from the main checkout run `jidoka run cleanup <run-id>`, then `JIDOKA_AGENT=all scripts/update-local.sh` (pulls, rebuilds, reinstalls, restarts the dashboard).

## Issue tracker

Specs and tickets are GitHub Issues with the default triage labels (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). Domain docs: `GLOSSARY.md`, `docs/adr/`.
