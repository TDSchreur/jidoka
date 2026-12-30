---
name: jidoka-setup
description: "Configure this repo for the engineering skills: set up its issue tracker, triage label vocabulary, domain doc layout, and verification commands. Run once per clone before first use of the other engineering skills; also moves an older committed setup (docs/agents, root jidoka.toml) into the uncommitted .jidoka folder."
disable-model-invocation: true
---

# Setup Jidoka

Scaffold the per-repo configuration that the engineering skills assume:

- **Issue tracker**: where issues live (GitHub by default; Azure Boards and local markdown are the other two)
- **Triage labels**: the strings used for the five canonical triage roles
- **Domain docs**: where `GLOSSARY.md` and ADRs live, and the consumer rules for reading them
- **Verification**: the project checks to run before merging, and the `.jidoka/jidoka.toml` that tells Jidoka which command its verification gates run and, when the project has a contract a tool can diff, which command its compatibility review runs

The setup configuration is personal to the person who ran this skill: it goes into a `.jidoka/` folder at the repo root that is kept out of git through the clone's `.git/info/exclude`. `GLOSSARY.md`, `GLOSSARY-MAP.md`, `docs/adr/` and the `## Commands` section are ordinary project documents.

This is a prompt-driven skill, not a deterministic script. Explore, present what you found, confirm with the user, then write.

## Process

### 1. Explore

Look at the current repo to understand its starting state. Read whatever exists; don't assume:

- `git remote -v` and `.git/config`: is this a GitHub repo? Which one? A remote on `dev.azure.com`, `ssh.dev.azure.com` or `*.visualstudio.com` is an Azure Repos repo. A remote on `codeberg.org`, or one for which `jidoka pr host --json` prints `provider` `forgejo`, is a Forgejo repo; ask whether a remote on an unrecognised host is a Forgejo server.
- `AGENTS.md` and `CLAUDE.md` at the repo root: does either exist? Is there an `## Agent skills` section left by an earlier version of this skill in either?
- `GLOSSARY.md` and `GLOSSARY-MAP.md` at the repo root, and the legacy `CONTEXT.md` / `CONTEXT-MAP.md`. If a legacy file exists, read it first. Only when it is a glossary of domain terms (or, for `CONTEXT-MAP.md`, a map of such glossaries), offer to `git mv` it to its `GLOSSARY` name and rewrite those names in `.jidoka/agents/domain.md`. Skip the offer for a file used for something else, such as notes for agents that `CLAUDE.md` or `AGENTS.md` links to.
- `docs/adr/` and any `src/*/docs/adr/` directories
- `.jidoka/`: does this skill's output already exist (`.jidoka/agents/`, `.jidoka/jidoka.toml`)? Does `.git/info/exclude` already list it? Resolve the clone's file with `git rev-parse --path-format=absolute --git-path info/exclude`.
- **An older layout** that committed its output: `docs/agents/*.md`, a `jidoka.toml` at the repo root, an `## Agent skills` section in `AGENTS.md` or `CLAUDE.md`, and `.jidoka/` or `.scratch/` lines in `.gitignore`. [migrate-older-layout.md](./migrate-older-layout.md) migrates it (step 4).
- `.jidoka/jidoka.toml`, or an older `jidoka.toml` at the repo root: does it already have a `[verify]` table, or a `[compat]` table?
- Public contracts that have a deterministic diff tool: an OpenAPI file (such as `openapi.yaml`), a Rust library crate (a `src/lib.rs` or `[lib]` that other crates use), or `.proto` files built with `buf` (a `buf.yaml`).
- `.scratch/`: a sign that a local-markdown issue tracker convention is already in use
- Is the `jidoka-triage` skill installed? (a `jidoka-triage` skill folder alongside this one, or `jidoka-triage` in your available skills.) This decides whether Section B runs at all.
- Verification instructions in agent instructions, contributing docs, build files and CI: which commands check formatting, linting, tests and other required checks? Distinguish quick checks from the full pre-merge verification.
- [Bounded contexts](https://martinfowler.com/bliki/BoundedContext.html): are there parts of the code with their own domain language, where the same word means different things? Look in top-level modules, the projects in a solution, workspace members and existing glossaries. Several packages or projects are not enough on their own, because they often share one language. Almost every repo has just one context; when in doubt, keep one.

### 2. Present findings and ask

Summarise what's present and what's missing. Then take the sections in order. One section, one answer, then the next.

Lead each section with the recommended answer so the user can accept it in a word. Give a one-line explainer only when the choice genuinely branches; skip the section entirely when exploration already settled it (Section B when `jidoka-triage` isn't installed, Section C when exploration found only one bounded context).

**Section A: Issue tracker.**

> Explainer: The "issue tracker" is where issues live for this repo. Skills like `jidoka-to-tickets`, `jidoka-triage`, and `jidoka-to-spec` read from and write to it. They need to know whether to call `gh issue create`, or write a markdown file under `.scratch/`. Pick the place you actually track work for this repo.

Default posture: these skills were designed for GitHub. If a `git remote` points at GitHub, propose that. If a `git remote` points at Azure Repos, propose Azure Boards. If it points at Forgejo, propose local markdown: Forgejo is not an issue tracker Jidoka supports, only a pull request host. For a self-hosted Forgejo server (any host other than `codeberg.org`), tell the user to run `git config jidoka.prProvider forgejo` so Jidoka opens pull requests there with `fj` (forgejo-cli), and `git config jidoka.forgejoUrl <web address>` when the server's web address differs from origin's host. Otherwise (or if the user prefers), offer these three, the only supported trackers:

- **GitHub**: issues live in the repo's GitHub Issues (uses the `gh` CLI)
- **Azure Boards**: issues live as work items in an Azure DevOps project (uses the `az` CLI with the `azure-devops` extension). Available for any repository host, including GitHub repos.
- **Local markdown**: issues live as files under `.scratch/<feature>/` in this repo (good for solo projects or repos without a remote)

The tracker is independent of where the code is hosted: a GitHub repo can track its work in Azure Boards, and an Azure Repos repo can use any of the three.

Record the choice in `.jidoka/agents/issue-tracker.md`. The GitHub template carries a "PRs as a request surface" flag, defaulted **off**. Leave it off: a user who wants external PRs in the triage queue can flip the flag in the file later. The Azure Boards template fixes this flag at **no**, because pull requests are not work items.

A GitHub tracker needs a reachable repo. When the user picks one and no `git remote` points at that host, get the repo URL from them and wire it up (`git init` if needed, `git remote add origin <url>`) before going further. Done when `gh repo view` prints the project from inside this directory; if it can't, stop and tell the user what's missing.

An Azure Boards tracker needs a reachable project and its process details. When the user picks it:

1. Ask for the organization URL (such as `https://dev.azure.com/<organization>`) and the project name.
2. Check the tooling and access in order. Run `az version`; if it fails, tell the user to install or fix the Azure CLI. Run `az extension show --name azure-devops`; if it fails, tell the user to install the Azure DevOps extension with `az extension add --name azure-devops`. Run `az devops invoke --org <org-url> --detect false --area wit --resource workitemtypes --route-parameters "project=<project>" --api-version 7.1`; if it fails, tell the user to check sign-in (`az login`, `az devops login` or `AZURE_DEVOPS_EXT_PAT`) and that the organization and project are correct and visible to them. Done when the work item types list prints. Never print a token.
3. From that list, propose a work item type for specs, one for tickets and one for bugs, and let the user confirm or change them. Don't assume the names of the Agile, Scrum, Basic or CMMI process; use what the project returns.
4. For each chosen type, read its states and their categories with `az devops invoke --org <org-url> --detect false --area wit --resource workitemtypestates --route-parameters "project=<project>" "type=<type>" --api-version 7.1`. Show the state per category (Proposed, InProgress, Completed, Removed) and propose the Removed state, or the Completed state when the type has none, as the "Wontfix state". Have the user confirm.
5. Fill in the configuration block of [issue-tracker-azure-boards.md](./issue-tracker-azure-boards.md) with these values.

If `az`, the extension, the sign-in, project access or any value of the configuration block is missing, stop and tell the user exactly what is missing and how to fix it. Do not write a partial `.jidoka/agents/issue-tracker.md`.

**Section B: Triage label vocabulary.** Skip this section entirely if the `jidoka-triage` skill isn't installed (exploration told you), since an uninstalled skill needs no labels.

If it is installed, ask exactly one question:

> Do you want to keep the default triage labels? (recommended: **yes**)

The defaults are the five canonical roles, each label string equal to its name: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. On **yes**, write them as-is. Only if the user says no, usually because their tracker already uses other names (e.g. `bug:triage` for `needs-triage`), collect the overrides so `jidoka-triage` applies existing labels instead of creating duplicates.

**Section C: Domain docs.** Default to **single-context** (one `GLOSSARY.md` + `docs/adr/` at the repo root). This fits almost every repo; write it without asking.

Offer **multi-context** (a root `GLOSSARY-MAP.md` pointing to per-context `GLOSSARY.md` files) only when exploration found several bounded contexts. Name each one with the evidence (where it lives, and a word that means something different there), then let the user confirm the contexts and the layout.

For a confirmed multi-context layout, draft a root `GLOSSARY-MAP.md` listing the contexts, their glossary paths and known relationships. If a map already exists or a legacy map will be renamed, preserve its contents and propose only the changes needed for the agreed layout.

**Section D: Verification commands.**

Present the checks found during exploration and recommend the complete set required before merging, including any relevant platform-specific checks. Ask the user to confirm or correct them. If none can be inferred, ask the user which commands to run; do not invent commands. If the user has no verification commands, explain that Doctor will report them missing and continue without creating an empty section.

Then offer to create `.jidoka/jidoka.toml`, recommending **yes**. When the file already exists, read its `[verify]` table first and compare it with the checks you found: keep it when it still matches, and otherwise propose only the specific changes, never a replacement. Jidoka's `verified` and `tickets-verified` gates run these commands themselves and refuse to pass without them. Propose:

- `command`: the full pre-merge verification;
- `ticket`: a quicker check for one ticket, only when the project has one (otherwise the full command is used);
- `windows-command` and `windows-ticket`: only when verification differs on Windows.

Each command is an argument array, such as `["make", "check"]`, started directly without a shell, so `&&`, pipes and redirects do not work. When the verification is several commands, point it at the project's own script or task-runner target that runs them all; if there is none, ask before creating one. Optionally set `timeout-minutes` (default 30). Skip the file when the user has no verification command, and say that the verification gates will refuse until it exists.

Offer a `[compat]` table only when exploration found such a contract; otherwise skip it without asking. `jidoka run compat` runs its `command` in the compatibility review, with every `{base}` replaced by the run's base commit (also in `JIDOKA_BASE_COMMIT`); exit 0 must mean no break. Propose the one that matches, with the real paths:

- OpenAPI: `["oasdiff", "breaking", "--fail-on", "ERR", "{base}:openapi.yaml", "openapi.yaml"]`; without `--fail-on`, oasdiff exits 0 even on a break.
- Rust library crate: `["cargo", "semver-checks", "--baseline-rev", "{base}"]`.
- Protobuf with buf: `["buf", "breaking", "--against", ".git#ref={base}"]`. A run's linked worktree has a `.git` file, not a folder, so ask the user to try it once in a worktree and adjust it.

Check that the tool is installed (`--version`). When it is not, say how to install it and ask; never install a tool without asking. Add `windows-command` only when the command differs on Windows. Skip the table when the user declines.

### 3. Confirm and edit

Show the user a draft of:

- The agreed `## Commands` section or changes to it, if any
- The `.jidoka/jidoka.toml` `[verify]` table and, when offered, the `[compat]` table, or the changes to existing ones, if the user agreed to them
- The contents of `.jidoka/agents/issue-tracker.md`, `.jidoka/agents/domain.md`, and `.jidoka/agents/triage-labels.md` (the last only when `jidoka-triage` is installed)
- The new or updated `GLOSSARY-MAP.md` when a multi-context layout was confirmed
- When step 4 applies, the list of moves and removals it will make

Let them edit before writing.

### 4. Migrate an older layout

Only when exploration found an older layout that committed its output, read [migrate-older-layout.md](./migrate-older-layout.md) and follow it before writing. On a clean repo, skip this step.

### 5. Write

When step 4 migrated an older layout, its moved files count as existing output: update them in place with the answers from Sections A to D instead of re-seeding them from the templates. Create `.jidoka/agents/` and write the docs files into it, using the seed templates in this skill folder as a starting point:

- [issue-tracker-github.md](./issue-tracker-github.md): GitHub issue tracker
- [issue-tracker-azure-boards.md](./issue-tracker-azure-boards.md): Azure Boards issue tracker
- [issue-tracker-local.md](./issue-tracker-local.md): local-markdown issue tracker
- [triage-labels.md](./triage-labels.md): label mapping (only if `jidoka-triage` is installed)
- [domain.md](./domain.md): domain doc consumer rules + layout

For a confirmed multi-context layout, write the agreed root `GLOSSARY-MAP.md` draft. If a map already exists, including one renamed from `CONTEXT-MAP.md`, apply only the agreed changes; do not replace it wholesale.

Write `.jidoka/agents/triage-labels.md` only when `jidoka-triage` is installed and Section B ran. When Section B ran on GitHub, create each configured label the tracker lacks (`gh label create`). On Azure Boards the triage labels are work item tags, which are created the first time they are applied, so there is nothing to create.

Write the agreed `.jidoka/jidoka.toml`, or apply only the agreed changes to an existing one, for example:

```toml
[verify]
command = ["make", "check"]
ticket = ["make", "check-quick"]

[compat]
command = ["oasdiff", "breaking", "--fail-on", "ERR", "{base}:openapi.yaml", "openapi.yaml"]
```

The file holds only the `[verify]` table and the optional `[compat]` table, and Jidoka refuses unknown keys. It is never committed: Jidoka reads it from the main checkout, because a run's worktree does not receive ignored files.

**Keep `.jidoka/` out of git.** Find the clone's exclude file with `git rev-parse --path-format=absolute --git-path info/exclude` (every worktree of the clone shares it) and add the line `/.jidoka/` when no line already ignores it (`.jidoka`, `/.jidoka` and `.jidoka/` count alike), creating the file and its folder if needed. Never put it in the project's `.gitignore`: that file is shared with colleagues who do not use Jidoka. `jidoka run begin` also adds `.scratch/` to the exclude file when a run starts, so setup does not. Check with `git status --short` that nothing under `.jidoka/` is listed.

Record the agreed verification commands under `## Commands` in `AGENTS.md` if it exists, otherwise in `CLAUDE.md`. Doctor reads `AGENTS.md` first when both files exist. If neither exists and there are commands to record, ask the user which one to create; don't pick for them. Never create `AGENTS.md` when `CLAUDE.md` already exists (or vice versa). Put one command per bullet in inline code (for example, `- Test: ` followed by the command in backticks). Distinguish quick checks from full pre-merge verification when applicable. Preserve existing instructions and unrelated commands; update an existing section in place instead of adding a duplicate. Doctor reads command snippets in bullets under this heading, so keep explanatory inline code out of those bullets. If the user provided no commands, leave the section unchanged.

This skill no longer writes an `## Agent skills` section: the engineering skills know to read `.jidoka/agents/` themselves.

### 6. Done

Tell the user the setup is complete, that its configuration is in `.jidoka/` (kept out of git through `.git/info/exclude`), where the verification commands were recorded, and which engineering skills will now read from these files. List the repository files setup created, changed, moved or removed, including the glossary map and the commands section when applicable, and remind the user to commit those changes. Say there is nothing to commit only when setup made no such changes. If no commands were provided, mention that verification remains unconfigured. Mention they can edit `.jidoka/agents/*.md` directly later; re-running this skill is only necessary if they want to switch issue trackers or restart from scratch, and each clone that uses Jidoka runs it once.
