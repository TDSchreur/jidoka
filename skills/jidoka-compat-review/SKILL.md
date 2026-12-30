---
name: jidoka-compat-review
description: "Review the changes since a fixed point (commit, branch, tag or merge-base) for breaking changes to public contracts: HTTP routes, schemas, CLI commands and flags, config keys, environment variables, file formats, events and exported APIs. Reports each removed, renamed or changed contract as breaking or not, and as approved or not by the spec's Compatibility section. Use when the user asks whether a branch, pull request or diff breaks callers, wants a compatibility or breaking-change review, or asks to \"check for breaking changes since X\"."
---

Review the changes since a fixed point for breaking changes to public contracts, and check each break against the spec.

- **Public contract**: anything outside the changed repository relies on. [contract-kinds.md](references/contract-kinds.md) lists the kinds.
- **Breaking change**: a change to a public contract after which an existing, correct caller fails or behaves differently: removing or renaming something, changing a type, a meaning or a default, making something optional required, or narrowing accepted input. Adding something optional is not breaking.
- **Approved break**: a breaking change the spec names explicitly and the user agreed to.

A spec given as a file path needs no tracker. When the spec is a tracker issue that you must fetch and the tracker is not described in `.jidoka/agents/issue-tracker.md` in the project's main checkout, tell the user to run `/jidoka-setup`.

## Process

### 1. Pin the fixed point

Whatever the user said is the fixed point (a commit SHA, branch name, tag, `main`, `HEAD~5`, etc.). If they didn't specify one, ask for it.

Capture these two commands once and run them from the repository root, because `git ls-files` only lists files below the current folder:

- `git diff --merge-base <fixed-point>`: the committed, staged and unstaged changes since the merge-base.
- `git ls-files --others --exclude-standard`: the new files Git does not track yet, without ignored files. They have no diff, so read them in full.

If `--merge-base` fails (it needs Git 2.30, and a single merge-base), run `git merge-base <fixed-point> HEAD`, then `git diff <that commit>`. Also note the list of commits via `git log <fixed-point>..HEAD --oneline`, which is empty when nothing is committed, and whether anything is uncommitted or untracked (`git status --porcelain`).

Before going further, confirm the fixed point resolves (`git rev-parse <fixed-point>`). Stop early only when it does not, or when there is no diff and there are no untracked files. Fail here, not inside the review sub-agent.

### 2. Identify the spec source

Use the spec source supplied by the caller, including a saved plan path, a tracker reference, or the spec itself. Fetch a supplied tracker reference using the tracker workflow. If you cannot read the supplied source, report the problem and ask for it before judging approvals.

When the caller supplies no spec source, look for the originating spec in this order:

1. Issue references in the commit messages (`#123`, `Closes #45`, etc.), fetched via the workflow in the tracker doc.
2. A spec file under `docs/`, `specs/`, or `.scratch/` matching the branch name or feature.
3. If nothing is found, ask the user where the spec is. If they say there isn't one, review without it and report every break as `approved: no spec`.

Approval comes only from the spec's Compatibility section (or, in a spec without one, a passage that names the break explicitly). A spec that asks for a rename approves the new name, not dropping the old one.

### 3. Spawn the review sub-agent

Run the review in one fresh sub-agent in the foreground, so the diff and the code it reads stay out of the caller's context. On Codex, start it with `fork_turns: "none"` on `spawn_agent`, with or without a model from the caller.

If the caller gives you a model and an effort for the review agent, start the sub-agent with them as "Starting a routed agent" in [model-routing.md](../jidoka-procedures/chunks/model-routing.md) of `jidoka-procedures` describes, and start a fresh subagent, not a fork, since a fork ignores `model`. That section also covers the check of the model the agent ran on; when it finds a different model, report that with the fallback line from "Reporting" in the same file. On a host it does not cover, use that host's own way of setting a subagent's model and effort. When the host does not take the model or refuses a setting, follow the bullet in "Starting a routed agent" that starts "If no entry's model is one the host takes", and report it with the "model routing not applied: <reason>" line from "Reporting" (when every listed model failed, the "model routing not applied: no listed model was accepted (<reason>)" line). Without a model and effort from the caller, start the sub-agent exactly as described here.

The sub-agent prompt should include:

- Both commands from step 1, to run from the repository root, and the commit list. Tell the reviewer that the untracked files are part of the change and to read them in full, since they have no diff.
- The path or fetched contents of the spec, or "no spec".
- The three definitions above and the content of [contract-kinds.md](references/contract-kinds.md), pasted in full (the sub-agent has no other access to them).
- The brief below, pasted in full.

> List the public contracts the diff adds, removes, renames or changes. Leave internal code out of the report entirely, in both lists: private or application-internal functions and modules, tests, refactors that keep every contract the same.
>
> For each removed, renamed or changed contract, decide whether it is breaking, using the definitions. Look beyond the diff when needed: a route can be built from constants or a prefix set elsewhere, a renamed type or field can be serialized, a default can live in another file, a flag can be read through an alias. A rename that keeps the old name working (an alias, a redirect, a deprecated re-export) is not breaking. When a spec is given, decide whether its Compatibility section approves each break.
>
> Note whether tests, docs, OpenAPI or schema files, changelogs or clients in the repository changed along with the contract. Treat them as signals, not proof: an updated test does not make a break safe, and a missing doc change does not make a change breaking.
>
> Report one line per removed, renamed or changed contract:
> `<file>:<line> | <contract kind and name> | <what changed> | breaking: yes/no | approved: yes/no/no spec`
> (`approved` is `-` when `breaking` is `no`). Put the breaking ones first, then the non-breaking changes, including added contracts, in a short separate list so the reader sees what was touched. When no public contract changed, report exactly "No public contract changed." Give each finding once, briefly, without preamble.

When the caller gave no model and the diff is small, or the host cannot start a sub-agent, read [contract-kinds.md](references/contract-kinds.md) and run the brief yourself in this session, on the output of the same two commands and with every untracked file read in full; when the caller did give a model, report "model routing not applied: no sub-agent available".

### 4. Report

Present the sub-agent's report under these headings:

- `## Breaking changes`: the breaking lines. Mark each unapproved break clearly; it needs the user's decision before merging.
- `## Other contract changes`: the non-breaking lines.

Internal code is not a contract: drop every line about a function, module or type that nothing outside the repository uses, even "for completeness", and leave out a heading with nothing under it. When nothing is left, report "No public contract changed."


End with a one-line summary: the number of unapproved breaks, approved breaks and other contract changes, and whether a spec was used. When uncommitted or untracked files were part of the review, say so and name them, also when no public contract changed.
