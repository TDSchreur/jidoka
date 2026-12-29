---
name: jidoka-implement-fast
description: Implement a spec and its tickets without TDD. Use for the Build stage of jidoka-fast or when implementation without TDD is requested.
---

# Implement Spec Fast

Implement the provided spec on a single feature branch. A clear user request with acceptance criteria can serve as the spec; tickets are optional. Use existing tickets when provided, without requiring new planning artifacts or tracker setup.

1. Read the request or spec and any tickets, identify dependencies, and inspect the relevant code and project instructions. Reuse context already gathered by the calling workflow. When given a ticket reference, also read its parent spec, if it has one, before you start: find it through the tracker's native parent link or the ticket's Parent section, as `.jidoka/agents/issue-tracker.md` describes, or, for a local Markdown ticket, in the `spec.md` of the feature folder that holds it. A plain request or a ticket without a parent needs no spec and no tracker setup, so do not ask for either.
2. Create or use the task's feature branch. Work sequentially in the current checkout, taking tickets whose dependencies are satisfied or implementing the agreed plan directly when there are no tickets.
3. Implement each ticket directly without invoking `jidoka-tdd` or requiring a red-green-refactor cycle. Add or update tests when they provide useful coverage of the changed behavior; for example, test a changed parsing branch, but do not add a test for a reworded log message. Tests need not precede implementation.
4. Run targeted or quick checks during iteration at the project's required cadence, fix failures, and verify the result against the acceptance criteria. Reuse passing results only while the checked code and its relevant inputs are unchanged; rerun affected checks after changes and honor stricter checks the project requires. Run the project's full verification at the point the calling workflow sets, or after the last ticket when used on its own; a missing tool or a failing check is a blocker, never something to skip.
5. Self-review the change before the final report: read its whole diff against the base, including uncommitted work, and check it against the project's documented coding standards and [standards-checklist.md](../jidoka-code-review/references/standards-checklist.md). Fix clear issues, such as an unclear name, an error or case skipped silently without a comment saying it is deliberate, or a parameter wider than the function uses, then rerun the affected checks. Report what the self-review found and fixed.
6. Report the completed work, checks performed, and any remaining blockers. Leave commits, pushing, and PR creation to the calling workflow unless the user explicitly requests them.

Do not require subagents, extra worktrees, a draft PR, or a separate code review as part of this skill.
