//! `jidoka doctor`: a report on whether this project and this machine are ready for Jidoka.
//! It only reads files, looks on `PATH` and asks `git` read-only questions, asks the pull request host's tool
//! whether it is signed in (`gh auth status`, `az extension show`, `az account show`), asks `rustup target list --installed`
//! in a Rust project on a non-Windows host (read-only), and, when a model-routing policy exists, asks an agent for its `--version`. It never runs the project's own commands, calls a model,
//! installs anything or needs the dashboard. The one thing it writes is a starter model-routing policy, and
//! only when `--create-model-routing` asks for it.

use crate::agent::Agent;
use crate::git::{Git, RealGit};
use crate::install::{bundled_skill_files, skills_root};
use crate::program::find_program;
use crate::routing::{POLICY_ORDER, create_starter, created_message, policy_path_in};
use serde::Serialize;
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

mod codex_agents;
mod provider;
mod routing;

/// Project files are not trusted: anything larger is not read.
const MAX_DOC_BYTES: u64 = 1 << 20;
/// How much of an agent's `--version` output doctor shows: a version line is short, so this only guards against
/// a program that prints something huge.
const VERSION_OUTPUT_CHARS: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Status {
    Pass,
    /// Something the user can supply: a file, a tool, an installed skill.
    Missing,
    /// Something is broken or cannot be read.
    Fail,
    /// A risk to read about that does not stop Jidoka, such as model routing that will not apply.
    Warning,
    /// Not looked at, with the reason, rather than reported as fine.
    Skipped,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Pass => "pass",
            Status::Missing => "missing",
            Status::Fail => "fail",
            Status::Warning => "warning",
            Status::Skipped => "skipped",
        }
    }
}

#[derive(Serialize, Debug)]
pub(crate) struct Check {
    id: &'static str,
    status: Status,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    fix: Option<String>,
    /// The agent a model-routing check is about, when the policy has an entry for each agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<&'static str>,
}

impl Check {
    /// Messages can contain text from the repository, so control characters never reach the terminal.
    fn new(
        id: &'static str,
        status: Status,
        message: impl AsRef<str>,
        fix: Option<String>,
    ) -> Self {
        Self {
            id,
            status,
            message: printable(message.as_ref()),
            fix,
            agent: None,
        }
    }
    /// Says which agent this check is about.
    fn for_agent(mut self, agent: &'static str) -> Self {
        self.agent = Some(agent);
        self
    }
    fn pass(id: &'static str, message: impl AsRef<str>) -> Self {
        Self::new(id, Status::Pass, message, None)
    }
    fn missing(id: &'static str, message: impl AsRef<str>, fix: impl Into<String>) -> Self {
        Self::new(id, Status::Missing, message, Some(fix.into()))
    }
    fn fail(id: &'static str, message: impl AsRef<str>, fix: impl Into<String>) -> Self {
        Self::new(id, Status::Fail, message, Some(fix.into()))
    }
    fn warning(id: &'static str, message: impl AsRef<str>, fix: impl Into<String>) -> Self {
        Self::new(id, Status::Warning, message, Some(fix.into()))
    }
    fn skipped(id: &'static str, message: impl AsRef<str>) -> Self {
        Self::new(id, Status::Skipped, message, None)
    }
    fn passed(&self) -> bool {
        self.status == Status::Pass
    }
    /// Whether this check makes Jidoka not ready. Warnings and skipped checks never do.
    fn blocks(&self) -> bool {
        matches!(self.status, Status::Missing | Status::Fail)
    }
}

/// Replaces control characters, such as terminal escape sequences, with a visible placeholder.
fn printable(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '\u{FFFD}' } else { c })
        .collect()
}

/// A remote URL for display: no credentials, query or fragment.
fn display_url(url: &str) -> String {
    let url = url.split(['?', '#']).next().unwrap_or(url);
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
            let host = authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host);
            if path.is_empty() {
                format!("{scheme}://{host}")
            } else {
                format!("{scheme}://{host}/{path}")
            }
        }
        // scp-like `user@host:path` carries a user name, not a secret, but is shortened the same way.
        None => url
            .rsplit_once('@')
            .map_or(url, |(_, rest)| rest)
            .to_string(),
    }
}

#[derive(Serialize, Debug)]
pub(crate) struct AgentReport {
    id: &'static str,
    usable: bool,
    checks: Vec<Check>,
}

#[derive(Serialize, Debug)]
pub(crate) struct Report {
    pub(crate) ok: bool,
    project: Vec<Check>,
    agents: Vec<AgentReport>,
    /// The pull request host and its tools. These checks never change `ok`.
    provider: Vec<Check>,
    /// Present only when a model-routing policy exists.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    model_routing: Vec<Check>,
}

/// Everything the checks look at besides the project folder, so tests can supply their own.
pub(crate) struct Machine<'a> {
    pub(crate) home: PathBuf,
    pub(crate) path: OsString,
    pub(crate) var: &'a dyn Fn(&str) -> Option<OsString>,
    /// What an agent's program prints for `--version`, if it can be asked.
    pub(crate) version: &'a dyn Fn(&Path) -> Option<String>,
    /// What `rustup target list --installed` prints, if rustup can be asked.
    pub(crate) rustup_targets: &'a dyn Fn(&OsString, &Path) -> Option<String>,
    /// How git is run.
    pub(crate) git: &'a dyn Git,
}

/// Checks the project at `project` and the listed agents (all of them when `agent` is `None`).
pub(crate) fn diagnose(project: &Path, agent: Option<Agent>, machine: &Machine) -> Report {
    let checked: Vec<Agent> = match agent {
        None => Agent::ALL.to_vec(),
        Some(agent) => vec![agent],
    };
    let git = git_checks(machine.git, project);
    // Later checks read from the work tree root, so they work from a subfolder or a linked worktree.
    let root = git_output(machine.git, project, &["rev-parse", "--show-toplevel"])
        .map_or_else(|| project.to_path_buf(), PathBuf::from);
    let mut project_checks = git;
    // `.jidoka/` is not committed, so a linked worktree has none: look in the main checkout.
    let setup =
        crate::repository::canonical_repository(&root).map_or_else(|| root.clone(), PathBuf::from);
    project_checks.push(setup_docs_check(&setup));
    project_checks.push(verification_check(&root, &machine.path));
    // A warning never blocks, so this check stays out of `shared_ok`.
    let windows_lint = windows_lint_check(&root, machine);
    let verify_command = verify_command_check(&setup);
    let compat_command = compat_command_check(&setup);
    let skills_version = skills_version_check(machine);
    let agents: Vec<AgentReport> = checked
        .into_iter()
        .map(|agent| {
            let mut checks = vec![executable_check(agent.name(), &machine.path)];
            checks.push(skills_check(agent, machine));
            AgentReport {
                id: agent.name(),
                usable: checks.iter().all(Check::passed),
                checks,
            }
        })
        .collect();
    let shared_ok = project_checks.iter().all(Check::passed);
    project_checks.push(verify_command);
    project_checks.push(compat_command);
    project_checks.extend(windows_lint);
    project_checks.extend(skills_version);
    let agents_ok = match agent {
        Some(_) => agents.iter().all(|a| a.usable),
        None => agents.iter().any(|a| a.usable),
    };
    let model_routing = routing::checks(&root, project, machine, agent);
    let provider = provider::checks(project, machine);
    Report {
        ok: shared_ok && agents_ok && !model_routing.iter().any(Check::blocks),
        project: project_checks,
        agents,
        provider,
        model_routing,
    }
}

/// What a git command that succeeded printed, or `None` when it failed or printed nothing.
pub(crate) fn git_output(git: &dyn Git, project: &Path, args: &[&str]) -> Option<String> {
    git.git(project, args).ok().filter(|text| !text.is_empty())
}

fn git_checks(git: &dyn Git, project: &Path) -> Vec<Check> {
    // Asked in the current folder, so a project folder that cannot be entered is not mistaken for no git.
    match git.git(Path::new("."), &["--version"]) {
        Ok(_) => {}
        Err(_) => {
            return vec![Check::fail(
                "git",
                "git is not available",
                "Install Git and make sure `git` is on PATH.",
            )];
        }
    }
    if git_output(git, project, &["rev-parse", "--is-inside-work-tree"]).as_deref() != Some("true")
    {
        return vec![Check::fail(
            "git",
            "this folder is not inside a Git repository",
            "Run the command from your project, or create a repository with `git init`.",
        )];
    }
    let mut checks = vec![Check::pass("git", "inside a Git repository")];
    match git_output(git, project, &["remote", "get-url", "origin"]) {
        None => {
            checks.push(Check::fail(
                "origin",
                "there is no `origin` remote",
                "Add one with `git remote add origin <url>`.",
            ));
            return checks;
        }
        Some(url) => checks.push(Check::pass(
            "origin",
            format!("origin is {}", display_url(&url)),
        )),
    }
    checks.push(
        match git_output(git, project, &["symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"]) {
            Some(head) => {
                let branch = head.strip_prefix("origin/").unwrap_or(&head);
                Check::pass("base-branch", format!("origin's default branch is {branch}"))
            }
            None => Check::missing(
                "base-branch",
                "git does not know origin's default branch",
                "Run `git remote set-head origin --auto`, or `git remote set-head origin <branch>`.",
            ),
        },
    );
    checks
}

/// The first of `AGENTS.md` and `CLAUDE.md` that is a regular file.
fn conventions_file(root: &Path) -> Option<PathBuf> {
    ["AGENTS.md", "CLAUDE.md"]
        .iter()
        .map(|name| root.join(name))
        .find(|path| fs::metadata(path).is_ok_and(|meta| meta.is_file()))
}

/// Reads a project file. The project is not trusted: only a regular file is read, and never more than
/// `MAX_DOC_BYTES`, so a device, a pipe or a file that grows cannot make doctor wait or fill memory.
fn read_doc(path: &Path) -> io::Result<String> {
    use io::Read;
    // Looked at before it is opened, because opening a named pipe waits for a writer. `metadata` follows
    // symlinks. The opened file is checked again below in case it was swapped in between.
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let file = fs::File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    if metadata.len() > MAX_DOC_BYTES {
        return Err(io::Error::other("larger than 1 MiB"));
    }
    let mut text = String::new();
    file.take(MAX_DOC_BYTES + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX_DOC_BYTES {
        return Err(io::Error::other("larger than 1 MiB"));
    }
    Ok(text)
}

/// Whether the setup output of `/jidoka-setup` is in `setup`, the main checkout that holds `.jidoka/`.
fn setup_docs_check(setup: &Path) -> Check {
    const FIX: &str = "Run `/jidoka-setup` once in the project. Its output stays in `.jidoka/`, which is not committed.";
    if setup.join(".jidoka/agents/issue-tracker.md").is_file() {
        Check::pass(
            "setup-docs",
            "the issue tracker docs in .jidoka/agents are in place",
        )
    } else {
        Check::missing(
            "setup-docs",
            "Jidoka setup is incomplete: .jidoka/agents/issue-tracker.md is missing (needed by /jidoka-full, and by the lighter workflows when a run reads or publishes a spec or tickets)",
            FIX,
        )
    }
}

/// The commands documented as bullets under `## Commands`, e.g. ``- Test: `cargo test` ``.
fn documented_commands(text: &str) -> Option<Vec<String>> {
    let mut lines = text
        .lines()
        .skip_while(|line| line.trim_end() != "## Commands");
    lines.next()?;
    let mut commands = Vec::new();
    for line in lines.take_while(|line| !line.starts_with("## ")) {
        let line = line.trim_start();
        if !(line.starts_with("- ") || line.starts_with("* ")) {
            continue;
        }
        let mut parts = line.split('`');
        parts.next();
        while let (Some(code), _) = (parts.next(), parts.next()) {
            if !code.trim().is_empty() {
                commands.push(code.trim().to_string());
            }
        }
    }
    Some(commands)
}

/// For a Rust project on a non-Windows host: whether a Windows target is installed, so verification can lint Windows-only code.
fn windows_lint_check(root: &Path, machine: &Machine) -> Option<Check> {
    if cfg!(windows) || !root.join("Cargo.toml").is_file() {
        return None;
    }
    let Some(targets) = (machine.rustup_targets)(&machine.path, root) else {
        return Some(Check::skipped(
            "windows-lint",
            "rustup is not available or the project's toolchain is not installed, so Windows targets were not checked",
        ));
    };
    Some(if targets.lines().any(|t| t.contains("-pc-windows-")) {
        Check::pass("windows-lint", "a Windows target is installed")
    } else {
        Check::warning(
            "windows-lint",
            "no Windows target is installed, so Windows-only code is not linted locally",
            "Run `rustup target add x86_64-pc-windows-gnu` in the project folder so the project's verification can lint Windows-only code.",
        )
    })
}

fn verification_check(root: &Path, path: &OsString) -> Check {
    const FIX: &str = "Add a \"## Commands\" section to AGENTS.md or CLAUDE.md with the checks to run before merging, one per bullet, for example \"- Test: `cargo test`\".";
    let Some(file) = conventions_file(root) else {
        return Check::missing(
            "verification",
            "no AGENTS.md or CLAUDE.md to read the commands from",
            FIX,
        );
    };
    let text = match read_doc(&file) {
        Ok(text) => text,
        Err(error) => {
            return Check::fail(
                "verification",
                format!("cannot read {}: {error}", file.display()),
                FIX,
            );
        }
    };
    let commands = documented_commands(&text).unwrap_or_default();
    if commands.is_empty() {
        return Check::missing(
            "verification",
            "no verification commands under \"## Commands\"",
            FIX,
        );
    }
    // Only a plain program name or path is looked up; anything with shell syntax is left alone.
    let not_found: Vec<String> = commands
        .iter()
        .filter_map(|command| command.split_whitespace().next())
        .filter(|program| {
            program
                .chars()
                .all(|c| c.is_alphanumeric() || "._-/+".contains(c))
        })
        .filter(|program| {
            if program.contains('/') {
                !root.join(program).is_file()
            } else {
                find_program(program, path).is_none()
            }
        })
        .map(str::to_string)
        .collect();
    if not_found.is_empty() {
        Check::pass(
            "verification",
            format!("{} documented command(s), all tools found", commands.len()),
        )
    } else {
        Check::missing(
            "verification",
            format!(
                "documented commands need tools that were not found: {}",
                not_found.join(", ")
            ),
            "Install the missing tools, or correct the commands in the \"## Commands\" section.",
        )
    }
}

/// Whether `.jidoka/jidoka.toml` names the command that `jidoka run gate <id> verified` runs. A warning, because
/// only those gates need it and they refuse with the same advice.
fn verify_command_check(setup: &Path) -> Check {
    use crate::verification::{CONFIG_FILE, Scope, parse_config};
    const FIX: &str = "Run `/jidoka-setup`, or create `.jidoka/jidoka.toml` in the main checkout (it is not committed) with a `[verify]` table whose `command` is the project's full verification as an argument array, for example `command = [\"cargo\", \"test\"]`.";
    let path = setup.join(CONFIG_FILE);
    if !path.exists() {
        return Check::warning(
            "verify-command",
            "there is no .jidoka/jidoka.toml, so `jidoka run gate <id> verified` cannot verify this project",
            FIX,
        );
    }
    match read_doc(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))
        .and_then(|text| parse_config(&text, &path))
    {
        Ok(config) => Check::pass(
            "verify-command",
            format!(
                ".jidoka/jidoka.toml verifies with `{}`",
                config.command(Scope::Full).join(" ")
            ),
        ),
        Err(error) => Check::warning(
            "verify-command",
            error.lines().next().unwrap_or_default(),
            FIX,
        ),
    }
}

/// Whether `.jidoka/jidoka.toml` names the contract-diff command that `jidoka run compat` runs. Skipped without
/// a `[compat]` table, which is optional; a warning when the table is wrong, because the command then refuses.
fn compat_command_check(setup: &Path) -> Check {
    use crate::verification::{CONFIG_FILE, parse_compat_config};
    const ID: &str = "compat-command";
    const FIX: &str = "Correct the `[compat]` table of `.jidoka/jidoka.toml` in the main checkout: `command` is the contract-diff command as an argument array, with `{base}` where the base commit goes, for example `command = [\"cargo\", \"semver-checks\", \"--baseline-rev\", \"{base}\"]`; or remove the table.";
    const NONE: &str = "no [compat] table in .jidoka/jidoka.toml, so `jidoka run compat` runs no contract-diff command";
    let path = setup.join(CONFIG_FILE);
    if !path.exists() {
        return Check::skipped(ID, NONE);
    }
    match read_doc(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))
        .and_then(|text| parse_compat_config(&text, &path))
    {
        Ok(Some(config)) => Check::pass(
            ID,
            format!(
                ".jidoka/jidoka.toml checks contracts with `{}`",
                config.command().join(" ")
            ),
        ),
        Ok(None) => Check::skipped(ID, NONE),
        Err(error) => Check::warning(ID, error.lines().next().unwrap_or_default(), FIX),
    }
}

fn executable_check(agent: &'static str, path: &OsString) -> Check {
    match find_program(agent, path) {
        Some(found) => Check::pass(
            "executable",
            format!("`{agent}` found at {}", found.display()),
        ),
        None => Check::missing(
            "executable",
            format!("`{agent}` is not on PATH"),
            format!("Install the {agent} command line tool and make sure `{agent}` is on PATH."),
        ),
    }
}

fn skills_check(agent: Agent, machine: &Machine) -> Check {
    let root = skills_root(agent, &machine.home, machine.var);
    // A skill counts as installed only when every file `install` writes for it is there, so an
    // install from an older release that lacks newer files is reported too.
    let mut absent: Vec<&str> = bundled_skill_files()
        .filter(|file| !root.join(file).is_file())
        .filter_map(|file| file.split('/').next())
        .collect();
    absent.dedup();
    if absent.is_empty() {
        Check::pass(
            "skills",
            format!("all jidoka skills are installed in {}", root.display()),
        )
    } else {
        Check::missing(
            "skills",
            format!(
                "skills not installed in {}: {}",
                root.display(),
                absent.join(", ")
            ),
            format!("Run `jidoka install --agent {}`.", agent.name()),
        )
    }
}

/// Compares the install record's version with this binary. No (or an unreadable) record adds no check.
/// A warning never blocks: the next `jidoka` command refreshes the skills by itself.
fn skills_version_check(machine: &Machine) -> Option<Check> {
    let path = crate::install_record::path_in(machine.var)?;
    let record = crate::install_record::read(&path).ok()??;
    let binary = env!("CARGO_PKG_VERSION");
    Some(if record.version == binary {
        Check::pass(
            "skills-version",
            format!("skills match this jidoka ({binary})"),
        )
    } else {
        let installed = if record.version.is_empty() {
            "an unknown version"
        } else {
            &record.version
        };
        Check::warning(
            "skills-version",
            format!("skills are outdated: installed from {installed}, this jidoka is {binary}"),
            "Run any `jidoka` command or `jidoka install`.",
        )
    })
}

/// The human-readable report.
pub(crate) fn render(report: &Report) -> String {
    fn line(check: &Check, indent: &str) -> String {
        let tag = check
            .agent
            .map_or(String::new(), |agent| format!(" [{agent}]"));
        let mut text = format!(
            "{indent}{:<8} {}{tag}: {}\n",
            check.status.as_str(),
            check.id,
            check.message
        );
        if let Some(fix) = &check.fix {
            text.push_str(&format!("{indent}         Fix: {fix}\n"));
        }
        text
    }
    let mut out = String::from("Project\n");
    for check in &report.project {
        out.push_str(&line(check, "  "));
    }
    out.push_str("\nAgents\n");
    for agent in &report.agents {
        out.push_str(&format!(
            "  {}: {}\n",
            agent.id,
            if agent.usable { "usable" } else { "not usable" }
        ));
        for check in &agent.checks {
            out.push_str(&line(check, "    "));
        }
    }
    out.push_str("\nProvider\n");
    for check in &report.provider {
        out.push_str(&line(check, "  "));
    }
    if !report.model_routing.is_empty() {
        out.push_str("\nModel routing\n");
        for check in &report.model_routing {
            out.push_str(&line(check, "  "));
        }
    }
    out.push_str(if report.ok {
        "\nReady: Jidoka can run here.\n"
    } else {
        "\nNot ready: fix the items above and run `jidoka doctor` again.\n"
    });
    out
}

/// Asks an agent's program for its version. This is the only command doctor runs, and it calls no model.
fn agent_version(program: &Path) -> Option<String> {
    // A relative path, such as one found through an empty `PATH` entry, would run a file from the project.
    if !program.is_absolute() {
        return None;
    }
    let output = Command::new(program).arg("--version").output().ok()?;
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .chars()
            .take(VERSION_OUTPUT_CHARS)
            .collect()
    })
}

/// Asks rustup which targets are installed, looking for it on `path`. Read-only.
/// It runs in the project, so a `rust-toolchain.toml` picks the toolchain; auto-install is off, so it cannot make rustup download.
fn rustup_targets(path: &OsString, project: &Path) -> Option<String> {
    let program = find_program("rustup", path)?;
    if !program.is_absolute() {
        return None;
    }
    let output = Command::new(program)
        .args(["target", "list", "--installed"])
        .current_dir(project)
        .env("RUSTUP_AUTO_INSTALL", "0")
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Runs the checks for the current folder and prints the report. Returns whether Jidoka is ready.
pub(crate) fn run(args: Args) -> Result<bool, Box<dyn std::error::Error>> {
    let machine = Machine {
        home: crate::install::home_dir()?,
        path: std::env::var_os("PATH").unwrap_or_default(),
        var: &|name| std::env::var_os(name),
        version: &agent_version,
        rustup_targets: &rustup_targets,
        git: &RealGit,
    };
    let Args {
        agent,
        json,
        create_model_routing: create,
    } = args;
    if let Some(create_for) = create {
        // With `--json` the note goes to stderr: stdout stays JSON.
        let note = create_model_routing(&create_for, &machine)?;
        if json {
            eprintln!("{note}");
        } else {
            println!("{note}\n");
        }
    }
    let report = diagnose(&std::env::current_dir()?, agent, &machine);
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", render(&report));
    }
    Ok(report.ok)
}

/// What `jidoka doctor` was asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Args {
    pub(crate) agent: Option<Agent>,
    pub(crate) json: bool,
    /// Write a starter model-routing policy first, when none exists, with an entry for each of these agents.
    pub(crate) create_model_routing: Option<Vec<Agent>>,
}

/// Writes a starter model-routing policy for `agent` unless a file is already there, and says what it did.
/// This is the one thing doctor writes, and only when asked.
fn create_model_routing(agents: &[Agent], machine: &Machine) -> Result<String, String> {
    let path = policy_path_in(|name| (machine.var)(name)).ok_or(
        if cfg!(windows) {
            "cannot work out the configuration folder for the model-routing policy; set APPDATA"
        } else {
            "cannot work out the configuration folder for the model-routing policy; set XDG_CONFIG_HOME or HOME"
        },
    )?;
    let shown = printable(&path.display().to_string());
    match create_starter(&path, agents) {
        Ok(true) => {
            let names: Vec<_> = agents.iter().map(|agent| agent.name()).collect();
            let named = match names.split_last() {
                Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
                _ => names.join(""),
            };
            let about = format!(
                "It is a starter policy for {named} that routes every stage (define, build, check, finish) of each."
            );
            Ok(created_message(&shown, Some(&about)))
        }
        // A link that points nowhere is "there" for creating but not for reading, so say which it is.
        Ok(false) if fs::metadata(&path).is_err() => Ok(format!(
            "{shown} is a link that points nowhere, so no policy is read from it. It was left unchanged."
        )),
        Ok(false) => Ok(format!("{shown} already exists and was left unchanged.")),
        Err(error) => Err(format!(
            "cannot create {shown}: {error}. Check that the folder can be written, or create the file yourself with the example at https://github.com/TDSchreur/jidoka/blob/develop/docs/model-routing.md."
        )),
    }
}

/// Reads `[--agent <name>] [--json] [--create-model-routing]` in any order.
pub(crate) fn parse_args(args: &[&str]) -> Result<Args, String> {
    let (mut agent, mut json, mut create) = (None, false, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "--json" => json = true,
            "--create-model-routing" => create = true,
            "--agent" => match args.next() {
                Some(name) => match Agent::parse(name) {
                    Some(_) if agent.is_some() => {
                        return Err("--agent can be given only once.".into());
                    }
                    Some(parsed) => agent = Some(parsed),
                    None => {
                        return Err(format!("Unknown agent {name:?}; use {}.", Agent::list()));
                    }
                },
                None => return Err(format!("--agent needs {}.", Agent::list())),
            },
            other => return Err(format!("Unknown option {other:?}.")),
        }
    }
    let create_model_routing = match (create, agent) {
        (false, _) => None,
        (true, Some(agent)) => Some(vec![agent]),
        // Without an agent the starter has an entry for each, which is what one file for all is for.
        (true, None) => Some(POLICY_ORDER.to_vec()),
    };
    Ok(Args {
        agent,
        json,
        create_model_routing,
    })
}

/// `jidoka doctor`: checks the installation and prints what it found. The exit status is 1 when something is wrong.
pub(crate) struct DoctorCommand;

impl crate::cli::Command for DoctorCommand {
    type Options = Args;
    /// Whether every check passed.
    type Outcome = bool;

    fn parse(words: &[&str]) -> Result<Args, Box<dyn std::error::Error>> {
        Ok(parse_args(words).map_err(crate::cli::usage_error)?)
    }

    fn run(args: &Args) -> Result<bool, Box<dyn std::error::Error>> {
        run(args.clone())
    }

    fn render(_: &Args, ok: bool) -> Result<crate::cli::Output, Box<dyn std::error::Error>> {
        Ok(crate::cli::Output::default().with_exit_code(u8::from(!ok)))
    }
}

#[cfg(test)]
mod tests;
