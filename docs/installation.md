# Installation

How to install, update and configure Jidoka. The [README](../README.md#install) has the short version.

See [Network and privacy](../README.md#network-and-privacy).

## Requirements

You need Linux x86-64 or Windows x86-64, `git`, and a supported coding agent (Codex, Claude Code, or GitHub Copilot). To open pull requests and watch CI, the workflows need the `gh` CLI on GitHub, or the Azure CLI (`az`) with its `azure-devops` extension on Azure Repos. On Forgejo they need [forgejo-cli](https://codeberg.org/forgejo-contrib/forgejo-cli#installation) (`fj`), signed in with `fj -H <host> auth login` (or, if `fj` does not support `login` for your server, an access token from Settings → Applications added with `fj -H <host> auth add-key <username>`); Forgejo has no CI watch ([Pull requests and CI](pull-requests.md)). Building from source also needs a Rust toolchain with Cargo.

## Install a release

Install the latest release with one command:

Linux x86-64:

```sh
curl -fsSL https://github.com/TDSchreur/jidoka/releases/latest/download/install.sh | sh
```

Windows x86-64 (PowerShell):

```powershell
irm https://github.com/TDSchreur/jidoka/releases/latest/download/install.ps1 | iex
```

Both installers download the prebuilt CLI, verify its release checksum, put it in place, and run `jidoka install`. That command asks which agents to install the Jidoka skills for (Codex, Claude Code, GitHub Copilot, one or more). Answer with numbers or names, such as `1,3` or `claude copilot`, or `all`. When the installer is piped into the shell, the question is read from the terminal. To skip the question, set `JIDOKA_AGENT` (or pass `--agent`) to the same kind of answer, such as `all`, `1,3` or a comma-separated list of names, before running the installer, for example `JIDOKA_AGENT=codex,claude` (`$env:JIDOKA_AGENT = 'codex,claude'` in PowerShell). Without `JIDOKA_AGENT` and without a terminal to ask on, `jidoka install` stops before installing anything. Each install replaces the bundled skill directories with the versions shipped in the CLI, so local edits to those skills are lost; other skills in the same folder are left alone. `jidoka install` records the agents and the version in `install.json` next to the model routing policy. To install skills for other agents later, run `jidoka install` again, or `jidoka install --agent claude` (or `codex` / `copilot`, or a comma-separated list such as `codex,claude`). Each install also replaces the model routing policy with the defaults for all agents; save custom settings first. After the binary is upgraded (by the one-line installer, `winget` or Cargo), the first command you run refreshes the installed skills for the recorded agents and replaces the model routing policy without asking. When no skills are set up yet, commands print one hint to run `jidoka install`; `jidoka doctor` reports skills that are behind the binary.

## Update

To update, re-run the one-line installer. It downloads the latest release for your platform, verifies its checksum and replaces the installed `jidoka`; the skills refresh on the next command. Restart a running dashboard afterwards.

Stop the dashboard before upgrading when you can; the dashboard keeps running the old version until you restart it. The release workflow checks Windows runtime imports and starts the Windows executable on a Windows runner.

## Skills folders and several Claude Code configs

Claude Code skills go to `$CLAUDE_CONFIG_DIR/skills` when `CLAUDE_CONFIG_DIR` is set (for example `~/.claude-work`), otherwise `~/.claude/skills`. Codex skills likewise honor `CODEX_HOME`, and Copilot skills honor `COPILOT_HOME` (otherwise `~/.copilot/skills`).

The dashboard and `jidoka run requests` use the same home directories to find session logs. When a Jidoka command records an agent session on a run, it also records that agent's home folder from the agent's environment, and the run's logs are read there. So a dashboard started without `CLAUDE_CONFIG_DIR` still finds the logs of a run whose Claude Code session used `~/.claude-work`. Skill refresh also resolves these directories from the current environment.

## Automatic skills setup and refresh

Ordinary commands can write outside the repository. When no install record exists, a command that finds the bundled skills already in an agent's default skills folder adopts them: it writes the install record and refreshes the skills. After an upgrade, the first command reinstalls the skills for the recorded agents and writes the new version to the record. Both write to the agents' skills folders and the Jidoka configuration directory, print one line on stderr, and never prompt. When no record exists and no bundled skills are found, the command prints a hint to run `jidoka install`. If a refresh fails, it prints a warning and the next command retries it. If `install.json` cannot be read, the command prints a warning naming the file; fix it by running `jidoka install`. `jidoka install`, `jidoka doctor`, `--help` and `--version` do not do this.


## Build from source

To build from source instead, run:

```sh
cargo run -- --help
cargo run -- --version
cargo run -- dashboard
```

The Rocket server binds to localhost, on port 4311 or a free port when 4311 is taken, and prints its URL; the CLI finds it through `dashboard.json` in the data folder. Press Ctrl+C to stop it. It stores run progress under `$XDG_DATA_HOME/jidoka/` (or `~/.local/share/jidoka/` when unset) on Linux, and `%LOCALAPPDATA%\jidoka\` on Windows. Keep it running while using Jidoka. After a merge, `scripts/update-local.sh` updates the checkout and prompts for one or more agents; `jidoka install` asks, and `JIDOKA_AGENT` (names, numbers or `all`) answers it without a prompt. To install from a checkout, use `cargo install --path . --locked`, ensure Cargo's bin directory is on PATH, and run `jidoka install --agent <codex|claude|copilot>`. Restart a previously running dashboard after upgrading.

## Switch between the official release and a local build

`scripts/switch-jidoka.sh` keeps one `jidoka` on your PATH: the official release in `~/.local/bin`, or the build from your checkout in Cargo's bin directory.

```sh
scripts/switch-jidoka.sh official   # remove the local build, install the latest release
scripts/switch-jidoka.sh local      # remove the official release, install this checkout
scripts/switch-jidoka.sh status     # show which installs exist
```

Each switch stops a running dashboard, removes the other install first, installs the chosen one and runs `jidoka install` to refresh the skills (`JIDOKA_AGENT` skips its question). Start the dashboard again afterwards with `jidoka dashboard`. The script is Linux only, like `scripts/update-local.sh`.

## Which build is running

The dashboard footer and `jidoka --version` show which build is running: the version number, such as `0.3.1`, for an official release, and `dev <commit>`, such as `dev 1a2b3c4`, for any other build, including builds from a checkout. A build without git information, such as from a source archive, shows `dev (unknown commit)`. Official release builds set `JIDOKA_RELEASE=1`.

## Windows Defender blocks the download

The Windows release is not code-signed. Windows Defender can therefore flag `jidoka.exe` as a false positive (for example `Trojan:Win32/Bearfoos.A!ml`; the `!ml` suffix marks a machine-learning heuristic, not a known malware signature) and remove it. The installer then stops with a message that names the antivirus block, and nothing is installed.

1. Check the file. Download `jidoka-windows-x86_64.exe` and `jidoka-windows-x86_64.exe.sha256` from the [latest release](https://github.com/TDSchreur/jidoka/releases/latest), and compare the hash: `(Get-FileHash -Algorithm SHA256 .\jidoka-windows-x86_64.exe).Hash` must equal the value in the `.sha256` file. Do not continue when it differs.
2. Report the false positive to Microsoft at <https://www.microsoft.com/wdsi/filesubmission> as a software developer, with the detection name from Windows Security > Protection history.
3. Once the hash matches, restore the file from Windows Security > Protection history (Allow on device), or ask your administrator to allow it, and run the installer again. Prefer allowing this one file over excluding a whole folder such as `%TEMP%`.

Each new release has a new hash, so it can be flagged again because the executable is unsigned.

