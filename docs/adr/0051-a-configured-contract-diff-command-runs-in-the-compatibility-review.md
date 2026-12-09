---
status: accepted
---

# A configured contract-diff command runs in the compatibility review

The compatibility review ([ADR-0049](0049-the-compatibility-review-always-runs-in-balanced-and-full.md)) is a model's judgment, while tools such as oasdiff, cargo-semver-checks and `buf breaking` find breaks in their contract deterministically. We decided that `.jidoka/jidoka.toml` gains an optional `[compat]` table whose `command` (and optional `windows-command`) `jidoka run compat <id>` runs in the run's worktree; the compatibility Review runs it first and treats its output as evidence next to `jidoka-compat-review`.

The contract with the tool: every `{base}` in an argument becomes the run's base commit (full SHA), which the command also gets as `JIDOKA_BASE_COMMIT`. Exit 0 means no break; any other exit, or the 30-minute timeout, means the tool reported a break or failed, and the agent records each unapproved break as a Finding under `compatibility`. The outcome is recorded as an `activity` run report, so the run record format does not change.

## Considered Options

- **Keys in `[verify]`, such as `compat-command`.** Rejected: `[verify]` and its required `command` would become a precondition for the compatibility command, and the verified gates mean something else. A separate table works with or without `[verify]`, and a file with only `[compat]` still makes the verified gates refuse.
- **A gate or a new run record field for the result.** Rejected: the tool's verdict still needs the spec to tell an approved break from an unapproved one, which the agent does when it records Findings; a run report is enough evidence and needs no format change.
- **Only the base commit in the environment.** Rejected: most tools take the baseline as an argument, and commands start without a shell that could expand a variable, so `{base}` is replaced in the arguments as well.
- **Require a clean worktree, as `verified` does.** Rejected: the result is evidence for the review, not a gate bound to a commit, so the report names HEAD instead.

## Consequences

- Projects without a contract a tool can diff configure nothing; `jidoka run compat` then says so and exits 0, and the review works as before.
- `jidoka doctor` reports the table as `compat-command`: skipped when absent, a warning that never blocks when wrong.
- A wrong key in `[compat]` makes the whole file invalid, so the verified gates refuse until it is fixed, as for any unknown key.
