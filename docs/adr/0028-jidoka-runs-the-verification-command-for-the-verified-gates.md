---
status: accepted
---

# Jidoka runs the verification command for the verified gates

> Partly superseded by [ADR-0029](0029-jidoka-setup-lives-in-a-folder-that-git-never-sees.md): the file is now `.jidoka/jidoka.toml` in the main checkout and is not committed, so the "committed `jidoka.toml`" option below no longer holds. The rest of this decision stands.

The `verified` and `tickets-verified` gates were self-reported: the agent ran whatever it took to be the project's verification and recorded `jidoka run gate <id> verified pass`, and Jidoka only bound the pass to the worktree HEAD. Whether verification ran, what ran and whether it passed depended on the model. We decided that Jidoka runs the verification itself. A project commits a `jidoka.toml` at the repository root whose `[verify]` table names the full command and, optionally, a quicker `ticket` command, Windows variants and a timeout. `jidoka run gate <id> verified` (and `tickets-verified`) takes no `pass` or `fail`: the CLI runs the command on the run's clean worktree HEAD, writes its output to a log in the data folder and records pass or fail from the exit status, bound to that commit. Without a configured command the gate refuses.

## Considered Options

- **Agent self-report (status quo).** Needs no configuration. Rejected: the result is not deterministic, which defeats the point of a gate at the run's most important check.
- **A git config setting such as `jidoka.verifyCommand`.** Like `jidoka.prProvider`, it would need no file in the repository. Rejected: it is set per clone, invisible to reviewers and other contributors, and a new clone silently has none.
- **A committed `jidoka.toml` (chosen).** Every clone, agent and run verifies the same way, and a change to the command is reviewed in a pull request. Read from the clean worktree, it equals the commit being verified.
- **A shell command string.** Familiar, and allows `&&` and pipes. Rejected: the same string means different things in `sh`, `cmd` and PowerShell, which breaks Linux and Windows parity ([ADR-0008](0008-linux-and-windows-are-supported-equally-macos-is-not.md)). Commands are argument arrays started without a shell, and a project with several steps points them at its own script; Windows variants cover projects whose verification differs per platform.
- **Fall back to the agent's report when no command is configured.** Keeps unconfigured projects working. Rejected: a fallback would make the gate's meaning depend on configuration nobody sees, and the project would never get the deterministic check. The gate refuses, naming `jidoka.toml` and its shape, and the agent asks the user to add it or blocks the run.

## Consequences

- Breaking change, accepted on 0.x: a project must commit a `jidoka.toml` with a `[verify] command` before a run can pass `verified` or `tickets-verified`. There is no migration; `jidoka-setup` offers to create the file and `jidoka doctor` warns when it is missing.
- The gate refuses a worktree with uncommitted changes, so the recorded commit is exactly what was verified, and discards the result when HEAD moves while the command runs.
- The verification command runs in its own process group on Linux. Jidoka kills the whole process tree on a timeout (with `taskkill /T` on Windows) and on Ctrl-C or termination kills the tree the same way, so interrupting `jidoka` stops the verification too; it then records nothing and exits with status 130. The terminal's Ctrl-C does not reach the separate process group, so Jidoka catches it with the `ctrlc` crate: the standard library has no signal handling without `unsafe` code, and `ctrlc` covers SIGINT, SIGTERM and SIGHUP on Linux and Ctrl-C, Ctrl-Break and closing the console on Windows.
- The dashboard API refuses a `verified` or `tickets-verified` pass that does not name the verified commit, so a raw API request cannot record a pass the way the old `pass` argument did.
- Known limit: the server checks that a pass carries the verified HEAD, but it cannot tell whether the command really ran. Anything that holds the CLI token can still post a pass for the current HEAD. Only a server that runs the command itself would close that gap.
- Judgement gates (`checks-recorded`, `no-actionable-findings`) are still recorded by the agent.
