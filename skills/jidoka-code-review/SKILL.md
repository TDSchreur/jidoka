---
name: jidoka-code-review
description: "Review the changes since a fixed point (commit, branch, tag, or merge-base) along two axes: Standards (does the code follow this repo's documented coding standards?) and Spec (does the code match what the originating issue/spec asked for?). Runs both reviews in parallel sub-agents and reports them side by side. Use when the user wants to review a branch, a PR, work-in-progress changes, or asks to \"review since X\". For a security review use jidoka-security-review."
---

Two-axis review of the changes since a fixed point the user supplies:

- **Standards**: does the code conform to this repo's documented coding standards?
- **Spec**: does the code faithfully implement the originating issue / spec?

Both axes run as **parallel sub-agents** so they don't pollute each other's context, then this skill aggregates their findings.

A spec given as a file path needs no tracker. When the spec is a tracker issue that you must fetch and the tracker is not described in `.jidoka/agents/issue-tracker.md` in the project's main checkout, tell the user to run `/jidoka-setup`.

## Process

### 1. Pin the fixed point

Whatever the user said is the fixed point (a commit SHA, branch name, tag, `main`, `HEAD~5`, etc.). If they didn't specify one, ask for it.

Capture these two commands once and run them from the repository root, because `git ls-files` only lists files below the current folder:

- `git diff --merge-base <fixed-point>`: the committed, staged and unstaged changes since the merge-base.
- `git ls-files --others --exclude-standard`: the new files Git does not track yet, without ignored files. They have no diff, so read them in full.

If `--merge-base` fails (it needs Git 2.30, and a single merge-base), run `git merge-base <fixed-point> HEAD`, then `git diff <that commit>`. Also note the list of commits via `git log <fixed-point>..HEAD --oneline`, which is empty when nothing is committed, and whether anything is uncommitted or untracked (`git status --porcelain`).

Before going further, confirm the fixed point resolves (`git rev-parse <fixed-point>`). Stop early only when it does not, or when there is no diff and there are no untracked files. Fail here, not inside two parallel sub-agents.

### 2. Identify the spec source

Look for the originating spec, in this order:

1. Issue references in the commit messages (`#123`, `Closes #45`, etc.), fetched via the workflow in the tracker doc.
2. A path the user passed as an argument.
3. A spec file under `docs/`, `specs/`, or `.scratch/` matching the branch name or feature.
4. If nothing is found, ask the user where the spec is. If they say there isn't one, the **Spec** sub-agent will skip and report "no spec available".

### 3. Identify the standards sources

Search the repo for every file that documents how code should be written. When `CODING_STANDARDS.md` or `CONTRIBUTING.md` exists, it must be on the list.

Also find the project's commit conventions (required trailers, attribution lines, message format) and its definition of a wording-only change to skills or docs, when it documents them. Add them to the sources.

On top of whatever the repo documents, the Standards axis always carries the smell baseline, the mock drift check for tests and, for projects that target more than one platform, the cross-platform checklist, all in [standards-checklist.md](references/standards-checklist.md). The three rules in that file bind all of them: the repo overrides, every finding is a judgement call, and a smell, mock drift or cross-platform item is reported only with a concrete harm.

### 4. Spawn both sub-agents in parallel

Issue both sub-agent calls together, in the foreground, and aggregate the reports they return. Start both with a fresh context, not as forks, with or without a model from the caller, so neither takes over the opinions of this session. On Codex, that means `fork_turns: "none"` on `spawn_agent`, with or without a model from the caller.

If the caller gives you a model and an effort for the review agents, start both sub-agents with them as "Starting a routed agent" in [model-routing.md](../jidoka-procedures/chunks/model-routing.md) of `jidoka-procedures` describes, and start fresh subagents, not forks, since a fork ignores `model`. That section also covers the check of the model each agent ran on; when it finds a different model, report that with the fallback line from "Reporting" in the same file. On a host it does not cover, use that host's own way of setting a subagent's model and effort. When the host does not take the model or refuses a setting, follow the bullet in "Starting a routed agent" that starts "If no entry's model is one the host takes", and report it with the "model routing not applied: <reason>" line from "Reporting" (when every listed model failed, the "model routing not applied: no listed model was accepted (<reason>)" line). Without a model and effort from the caller, start the sub-agents exactly as described here.

**Standards sub-agent prompt** should include:

- Both commands from step 1, to run from the repository root, and the commit list. Tell the reviewer that the untracked files are part of the change and to read them in full, since they have no diff.
- The list of standards-source files you found in step 3, **plus the content of `references/standards-checklist.md`** (smell baseline, cross-platform checklist, test check and their three rules) pasted in full (the sub-agent has no other access to it).
- The project's commit conventions and wording-only definition from step 3, when documented. Tell the reviewer to judge commit messages and wording-only exemptions only against what is documented, and not to guess or report on undocumented conventions.
- The agent-skill check, pasted in full: when the diff changes what an agent skill (a `SKILL.md` or a file it references) makes the agent do, decide, output or promise, and no commit carries a `Skill check:` line with eval or forward-test evidence, report it as a judgement call. Wording-only changes are exempt. Uncommitted changes have no commit yet, so do not report a missing line for them.
- The brief: "Report, per file/hunk where relevant, (a) every place the diff violates a documented standard: cite the standard (file + the rule); (b) any baseline smell that causes a concrete harm in this diff: name the smell, the harm and the hunk, and leave out every other smell without mentioning it; (c) any mock drift, only when you can show from a source that the real dependency differs: name the mocked behaviour and that source; and (d) any agent-skill change without a `Skill check:` as described above. Distinguish hard violations from judgement calls: documented-standard breaches can be hard, but baseline smells, mock drift, cross-platform findings and the agent-skill check are always judgement calls, and a documented repo standard overrides the baseline. Skip anything tooling enforces. Give each finding once, briefly, without preamble."

**Spec sub-agent prompt** should include:

- Both commands from step 1, to run from the repository root, and the commit list. Tell the reviewer that the untracked files are part of the change and to read them in full, since they have no diff.
- The path or fetched contents of the spec.
- The brief: "Report: (a) requirements the spec asked for that are missing or partial; (b) behaviour in the diff that wasn't asked for (scope creep); (c) requirements that look implemented but where the implementation looks wrong. When the change has a runnable entrypoint (application, server, CLI), start it once from a working directory a user would realistically use, with its default configuration, and check the main path the spec describes; say what you ran. Quote the spec line for each finding. Give each finding once, briefly, without preamble."

If the spec is missing, skip the Spec sub-agent and note this in the final report.

### 5. Aggregate

When uncommitted or untracked files were part of the review, say so first and name them.

Present the two reports under `## Standards` and `## Spec` headings, verbatim or lightly cleaned. Do **not** merge or rerank findings, because the two axes are deliberately separate (see _Why two axes_).

End with a one-line summary: total findings per axis, and the worst issue _within each axis_ (if any). Don't pick a single winner across axes: that's the reranking the separation exists to prevent.

## Why two axes

A change can pass one axis and fail the other:

- Code that follows every standard but implements the wrong thing → **Standards pass, Spec fail.**
- Code that does exactly what the issue asked but breaks the project's conventions → **Spec pass, Standards fail.**

Reporting them separately stops one axis from masking the other.
