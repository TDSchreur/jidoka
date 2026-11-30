---
status: accepted
---

# A cleaned-up run keeps a workspace-removed marker

`run cleanup` clears a run's worktree and branch, so `run inspect` and `run check` could not tell a cleaned-up run from one that never recorded a worktree, and both said "never recorded". The run record now has a `workspace_removed` marker. `run cleanup` sets it when the run had a recorded worktree, for a merged pull request (through the new `workspace-cleaned-up` lifecycle action) and for `--discard`. `run update --worktree` resets it when it records a worktree again. With the marker set, `run inspect` and `run check` say "removed by run cleanup" for the worktree and branch, and "the worktree was removed by run cleanup" for the checks that need the worktree.

## Considered Options

- **Derive it from the activity text ("Cleaned up worktree and branch").** Rejected: any later update overwrites the activity, so the answer would change as the run goes on.
- **Derive it from the completion.** Rejected: a merged cleanup sets no completion, and a CI or merged completion says nothing about whether the worktree still exists.
- **Keep the worktree and branch paths and add a removed marker.** Rejected: other code treats a recorded worktree as live, for example finding a run by its worktree and the verification gates.
- **Add a new check state to `run check --json`.** Rejected: it changes the JSON contract for consumers. The state stays `unknown`, and the `found` text says why.

## Consequences

- A run that recorded only a branch gets no marker when cleaned up, because it never recorded a worktree to remove.
- Records cleaned up before this change have no marker and still read "never recorded". There is no migration.
