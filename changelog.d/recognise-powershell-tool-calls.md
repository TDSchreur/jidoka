## Fixed

- Usage attribution and `jidoka run requests` read the commands of Claude Code's `PowerShell` tool and Copilot CLI's `powershell` tool, so on Windows a `jidoka` command again ties a session to its run, tells the coordinator from its subagents and lands in the right category (#818).
