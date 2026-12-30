## Run ownership

The session that starts a run coordinates it to the end: the stages in order, the `jidoka` commands, run reporting, the interview and the hand-off of reviews. Individual tasks (a ticket, a review, a lookup, the pull request text) may go to agents as the workflow and model routing say; never the whole run or several stages to one agent. This holds even when other instructions say to delegate tasks.


## Using the bundled skills

In this project's checkout, the bundled skills are in `skills/<name>/`; in an installed bundle, they are siblings of this directory; otherwise use the installed skills. `jidoka-grill-with-docs`, `jidoka-to-spec`, `jidoka-to-tickets` and `jidoka-implement` can only be invoked by the user, so the skill tool may refuse them: read their `SKILL.md` from that location instead. A workflow's instructions take precedence where they differ from those skills.


## Continuing a run

When the user asks you to continue an existing run, or gives you a run ID, read its context with `jidoka run inspect <id>` (`--json` for structured output) before changing anything, and check the recorded state against reality. Fields shown as unknown were never recorded: do not guess them. A run that `begin` blocked for a session warning is resumed as Workspace describes when this is the fresh session the user started for it.

Run `jidoka run check <id>` to compare the recorded state with the repository. It only reads. It reports each check below as matching, differing (with what it found) or unknown, and as not checked when it needs a worktree that is missing or differs. It exits 0 when nothing differs and 2 when something does. Every uncommitted change counts as a difference, so judge whether a listed change is expected. The checks:

1. The recorded repository exists and shares its git directory with the worktree.
2. The recorded worktree exists and git lists it as a worktree.
3. That worktree is on the recorded branch.
4. The recorded base commit is an ancestor of `HEAD`.
5. The worktree has no unexpected changes, and any commits not yet pushed are listed.

Report every discrepancy and unknown to the user with what you found. Never reset, clean, check out over, delete or discard anything to make the state match, and start no new work while something differs; ask the user how to proceed. If everything matches, read the recorded spec or saved plan (it holds the acceptance criteria), then continue in the recorded worktree from the recorded stage, at the first ticket not done, recording new context as you go.


## Workspace

Each run must have its own fresh git worktree. Never switch branches or modify files in the user's main checkout, because the user may be working in it; the dedicated run worktree is where changes belong. Determine the project's documented PR base branch, otherwise the remote default from `git symbolic-ref refs/remotes/origin/HEAD`, and fetch it with `git fetch origin <base>`.

If the user explicitly starts this run in a fresh, dedicated worktree (for example one their agent environment provisioned), it may be the run's worktree.
Verify that it is a linked worktree, is clean, has not been used for another run, and its `HEAD` equals `origin/<base>` after the fetch.
Use a new feature branch there; use an already checked-out branch only if it was created for this run and is not the base.
Do not reset, clean or discard changes to make a worktree eligible.
Then `jidoka run begin` is not used, because it makes its own worktree: run `jidoka run start`, then record the worktree, branch and base commit with `jidoka run update`, as Run reporting describes.
Also make sure `.jidoka/` and `.scratch/` are listed in the clone's `.git/info/exclude` (shared by every worktree; find it with `git rev-parse --path-format=absolute --git-path info/exclude`), adding the missing ones.
Never commit them, and never edit the project's `.gitignore` for them.
If any condition is not met, create a new worktree instead, or stop and explain the constraint if the environment cannot.

Otherwise create the run and its workspace with `jidoka run begin "<short task title>" --agent <agent> --mode <the workflow's name> --base <base>`, where `<base>` is the project's documented PR base branch (without `--base` it uses the remote default).
It creates the run, fetches the base, creates the worktree from `origin/<base>` on a new branch named from the title (`--branch <name>` chooses one), records mode, worktree, branch and base commit, and prints them with the run ID, followed by the Define stage's instructions as `jidoka run next <id>` would (not when it prints a session warning); `--json` prints them as data, the instructions under `next`.
Keep the printed run ID.
If it ends with a blocked run and a retry command, fix what the reason says (or ask the user), then run the retry command: it finishes what the failed attempt left and never deletes, resets or cleans anything.
`begin` also adds missing `.jidoka/` and `.scratch/` entries to the clone's `.git/info/exclude` and reports them (`exclude_added` in `--json`) or a warning; nothing to commit, as `.gitignore` is left alone.
If the worktree cannot be created, mark the run blocked with the reason and stop.

If `begin` prints a session warning (`session_warning` in `--json`: this agent session is already recorded on another run), stop before doing any run work. Tell the user, name the fresh-session command from the warning, and ask whether to continue the new run in a fresh session (they start one and give you the run ID, which the continuation procedure picks up) or here anyway. When the warning says the other run is unfinished, say in the question that continuing here leaves the new run's token usage untracked unless that run is finished or cleaned up first. Do not carry on until they answer. `begin` has blocked the run while it waits (if the warning says it could not, run `jidoka run block` yourself); once the user answers, whoever continues (this session or the fresh one) runs `jidoka run resume <id> --source "<the user's choice>"`, then `jidoka run next <id>`. Never clear or compact the session yourself.

Run every later stage from the run's worktree: Define files, Build, checks, `jidoka run update` commands, commit, push and the pull request. A writable worktree does not necessarily grant write access to shared Git metadata or the network: report any permission you need rather than assuming it.

