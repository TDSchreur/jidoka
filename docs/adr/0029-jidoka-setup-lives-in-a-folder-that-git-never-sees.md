---
status: accepted
---

# Jidoka's setup lives in a `.jidoka/` folder that git never sees

Colleagues who do not use Jidoka work in the same repositories, and `/jidoka-setup` put Jidoka files into them: `docs/agents/*.md`, a root `jidoka.toml`, an `## Agent skills` section in `AGENTS.md` or `CLAUDE.md`, and `.jidoka/` and `.scratch/` lines that `jidoka run begin` added to the committed `.gitignore`. We decided that the setup output is personal to the clone: `.jidoka/agents/{issue-tracker,triage-labels,domain}.md` and `.jidoka/jidoka.toml` (same `[verify]` format as before), ignored through the clone's `.git/info/exclude`. `GLOSSARY.md`, `docs/adr/` and the `## Commands` section stay in the repository as ordinary project documents.

## Considered Options

- **Ignore `.jidoka/` in `.gitignore`.** Simple and visible. Rejected: the `.gitignore` line is itself a committed Jidoka trace that every colleague gets. `.git/info/exclude` is local, and every worktree of a clone reads it. `jidoka run begin` uses the same file for `.jidoka/` and `.scratch/` instead of editing and asking the agent to commit the worktree's `.gitignore`.
- **Keep the `## Agent skills` section in a gitignored local instruction file** (`CLAUDE.local.md` or similar). Rejected: only Claude Code reads such a file additively. Codex's override file replaces `AGENTS.md` and Copilot has no local file, which breaks the parity rule between agents. The section only told skills where the setup docs live, so the bundled skills now read the fixed path `.jidoka/agents/` and the section is dropped.
- **Per-clone git config instead of files.** Rejected for the same reason ADR-0028 rejected it for the command: the tracker and verification docs are multi-line and need to be read and edited by people and agents.
- **Keep `jidoka.toml` committed** and move only the rest. Rejected by the user: the goal is no Jidoka files in the shared repository.

## Consequences

- Breaking change, accepted on 0.x: nothing reads `docs/agents/`, a root `jidoka.toml` or the `## Agent skills` section any more. There is no compatibility layer. Re-running `/jidoka-setup` is the migration: it moves the files into `.jidoka/`, removes the section and offers to remove old `.gitignore` lines, and leaves the removals uncommitted for the user to commit.
- A run's worktree does not receive ignored files. The verification gate reads `.jidoka/jidoka.toml` from the main checkout the run records, `jidoka doctor` looks for `.jidoka/agents/issue-tracker.md` in the main checkout, and the Tracker setup procedure copies `.jidoka/agents/` into the worktree for skills that read it. The copy is ignored by git, so it never reaches a pull request.
- **Trade-off against [ADR-0028](0028-jidoka-runs-the-verification-command-for-the-verified-gates.md):** that decision chose a committed `jidoka.toml` so every clone verifies the same way and a change to the command is reviewed in a pull request. This decision gives that up: the command is now per clone, not reviewed and not shared, and a clone without `.jidoka/jidoka.toml` has no verified gate until setup runs. The gate, its evidence and the HEAD binding are unchanged. Projects that want a shared command can point it at a committed script, as before.
- Each clone that uses Jidoka runs `/jidoka-setup` once. Other clones and agents see no difference in the repository.
