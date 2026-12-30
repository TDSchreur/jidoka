---
name: jidoka-implement
description: "Implement the result of /jidoka-to-spec and /jidoka-to-tickets in code, using jidoka-tdd when project instructions allow test-first work. Use for the Build stage of jidoka-full, or when test-first implementation of a spec and tickets is requested. For implementation without test-first cycles use jidoka-implement-fast or jidoka-implement-balanced."
disable-model-invocation: true
---

# Implement Spec

Adapted from the `jidoka-implement` skill in mattpocock/skills (MIT); see the license installed with this skill.

Implement the provided spec and its tickets on a single feature branch, using test-first development when project instructions allow it. The tickets are a **task graph** with blocking relationships, not a list of steps, so always take a ticket whose blockers are done.

The issue tracker is described in `.jidoka/agents/issue-tracker.md` in the project's main checkout (a run's worktree has a copy). If it is missing and the work needs the tracker, tell the user to run `/jidoka-setup`.

1. Read the spec and tickets, identify dependencies, and inspect the relevant code and project instructions. Reuse context already gathered by the calling workflow. When given a ticket reference, also read its parent spec, if it has one, before you start: find it through the tracker's native parent link or the ticket's Parent section, as `.jidoka/agents/issue-tracker.md` describes, or, for a local Markdown ticket, in the `spec.md` of the feature folder that holds it. A plain request or a ticket without a parent needs no spec and no tracker setup, so do not ask for either.
2. Create or use the task's feature branch. Work sequentially in the current checkout, one ticket at a time.
3. Build each ticket with `jidoka-tdd` when project instructions allow test-first development; otherwise follow the project’s test approach and scope.
4. Run targeted or quick checks during iteration and fix failures, following the project's required cadence. Run the project's full verification at the point the calling workflow sets, or after the last ticket when used on its own; a missing tool or a failing check is a blocker, never something to skip. Find verification in the project's agent instructions, contributing docs or build files; if none is found, ask the user once, or report it when unattended. Reuse a passing result only while the checked code and relevant inputs are unchanged, and honor stricter project requirements.
5. Resolve each finished ticket the way the issue tracker closes work, unless the calling workflow handles that.
6. Self-review the change before the final report: read its whole diff against the base, including uncommitted work, and check it against the project's documented coding standards and [standards-checklist.md](../jidoka-code-review/references/standards-checklist.md). Fix clear issues, such as an unclear name, an error or case skipped silently without a comment saying it is deliberate, or a parameter wider than the function uses, then rerun the affected checks. Report what the self-review found and fixed.
7. Verify the result against the spec. Report the completed work, tests added, checks performed, and any remaining blockers. Leave commits, pushing, and PR creation to the calling workflow unless the user explicitly requests them.

Do not require subagents, extra worktrees, a draft PR, or a separate code review as part of this skill.
