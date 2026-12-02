//! `jidoka run check`: compares what a run records with the repository, without changing anything.

use crate::{
    git::{Git, first_line},
    run::{Run, Stage, TicketStatus, inspect::shown},
};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Run metadata for comparing the workspace and advising on ticket progress.
///
/// `None` is a field that was never recorded, unless `workspace_removed` says
/// `run cleanup` cleared the worktree and branch.
#[derive(Clone, Debug, Default)]
pub(crate) struct Recorded {
    pub(crate) id: String,
    pub(crate) repository: Option<String>,
    pub(crate) worktree: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) base_commit: Option<String>,
    pub(crate) workspace_removed: bool,
    build_awaits_ticket: bool,
}

impl From<Run> for Recorded {
    fn from(run: Run) -> Self {
        let build_awaits_ticket = run.stage == Stage::Build
            && run.active_ticket().is_none()
            && run
                .tickets
                .iter()
                .any(|ticket| ticket.status == TicketStatus::Pending);
        Self {
            id: run.id,
            repository: run.repository,
            worktree: run.worktree,
            branch: run.branch,
            base_commit: run.base_commit,
            workspace_removed: run.workspace_removed,
            build_awaits_ticket,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum CheckName {
    Repository,
    Worktree,
    Branch,
    BaseCommit,
    WorkingTree,
}

impl CheckName {
    /// The same name as in `--json`.
    fn label(self) -> &'static str {
        match self {
            CheckName::Repository => "repository",
            CheckName::Worktree => "worktree",
            CheckName::Branch => "branch",
            CheckName::BaseCommit => "base-commit",
            CheckName::WorkingTree => "working-tree",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum State {
    /// The repository agrees with the record.
    Matches,
    /// The repository does not agree, or git failed there; `found` says what happened.
    Differs,
    /// The field was never recorded or `run cleanup` removed it, so there is nothing to compare.
    Unknown,
    /// The check needs the recorded worktree, which is missing or differs.
    NotChecked,
}

impl State {
    /// The same name as in `--json`.
    fn label(self) -> &'static str {
        match self {
            State::Matches => "matches",
            State::Differs => "differs",
            State::Unknown => "unknown",
            State::NotChecked => "not-checked",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Check {
    pub(crate) check: CheckName,
    pub(crate) state: State,
    /// The recorded value, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) recorded: Option<String>,
    /// What was found, or why the check could not run.
    pub(crate) found: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Report {
    pub(crate) run: String,
    /// True when no check differs; unknown fields do not count against it.
    pub(crate) consistent: bool,
    pub(crate) exit_code: u8,
    pub(crate) checks: Vec<Check>,
    /// Uncommitted paths in the worktree: the status letters and the path, as `git status --porcelain`
    /// gives them, with leading spaces removed.
    pub(crate) changes: Vec<String>,
    /// Commits of HEAD that no remote-tracking branch has, as of the last fetch: `<hash> <subject>`.
    pub(crate) unpushed: Vec<String>,
    /// Why the commits that are not pushed could not be listed, when they could not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) unpushed_unknown: Option<String>,
    /// What to do when Build has uncommitted changes and no ticket in progress.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) advisory: Option<String>,
}

/// The exit status when a check differs; 1 is left for problems.
pub(crate) const DIFFERS_EXIT: u8 = 2;

/// The most changed paths and unpushed commits that are listed.
const LIST_LIMIT: usize = 50;

/// Settings put before every git command, so that the fsmonitor hook and a signature check through
/// `gpg.program` do not run. Clean and process filters that the repository sets in its attributes can
/// still run during `git status`, as they do for any `git status` there.
const SAFE_CONFIG: [&str; 4] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "log.showSignature=false",
];

/// Runs a reading git command with the safe settings in front.
fn read(git: &dyn Git, dir: &Path, args: &[&str]) -> Result<String, String> {
    git.git(dir, &[&SAFE_CONFIG[..], args].concat())
}

/// The exit status of a reading git command, with the safe settings in front.
fn read_status(git: &dyn Git, dir: &Path, args: &[&str]) -> Result<i32, String> {
    git.status(dir, &[&SAFE_CONFIG[..], args].concat())
}

/// `[--json]`.
pub(crate) fn parse_options(options: &[&str]) -> Result<bool, String> {
    let mut json = false;
    for arg in options {
        match *arg {
            "--json" if !json => json = true,
            "--json" => return Err("--json was given twice.".into()),
            other => return Err(format!("Unexpected option {other:?}.")),
        }
    }
    Ok(json)
}

/// The path with symbolic links resolved, without the `\\?\` prefix Windows adds, so two spellings of
/// one directory compare equal.
pub(crate) fn canonical_dir(path: &Path) -> Option<PathBuf> {
    let real = path.canonicalize().ok()?;
    Some(match real.to_string_lossy().strip_prefix(r"\\?\") {
        Some(plain) => PathBuf::from(plain),
        None => real,
    })
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (canonical_dir(a), canonical_dir(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn git_error(error: &str) -> String {
    shown(first_line(error))
}

fn display(path: &Path) -> String {
    shown(&path.display().to_string())
}

/// The lengths of a commit id that `is_commit_id` accepts when checking a run.
/// Git abbreviates to 4 digits at least, and SHA-256 ids have 64. Looser than `run`'s `BASE_COMMIT_LENGTH`, which
/// bounds what an update may set.
const ACCEPTED_COMMIT_ID_LENGTH: std::ops::RangeInclusive<usize> = 4..=64;

/// A full or abbreviated commit id: 4 to 64 hexadecimal digits.
fn is_commit_id(text: &str) -> bool {
    ACCEPTED_COMMIT_ID_LENGTH.contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The common git directory of the repository that `dir` belongs to.
fn common_dir(git: &dyn Git, dir: &Path) -> Result<PathBuf, String> {
    read(
        git,
        dir,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .map(PathBuf::from)
}

fn entry(check: CheckName, state: State, recorded: Option<&String>, found: String) -> Check {
    Check {
        check,
        state,
        recorded: recorded.map(|value| shown(value)),
        found,
    }
}

/// The `found` text for a worktree or branch that `run cleanup` cleared, shown instead of "never recorded".
const REMOVED_BY_CLEANUP: &str = "removed by run cleanup";
/// The `found` text for checks that need the worktree, which `run cleanup` removed; it names the cause so
/// the user does not look for a worktree that was never recorded.
const WORKTREE_REMOVED: &str = "the worktree was removed by run cleanup";

/// What was found at the recorded worktree path.
enum Worktree {
    NotRecorded,
    Removed,
    Missing,
    NotGit(String),
    Git { dir: PathBuf, common: PathBuf },
}

impl Worktree {
    fn find(git: &dyn Git, run: &Recorded) -> Worktree {
        let Some(path) = &run.worktree else {
            return if run.workspace_removed {
                Worktree::Removed
            } else {
                Worktree::NotRecorded
            };
        };
        let dir = PathBuf::from(path);
        if !dir.is_dir() {
            return Worktree::Missing;
        }
        match common_dir(git, &dir) {
            Ok(common) => Worktree::Git { dir, common },
            Err(error) => Worktree::NotGit(git_error(&error)),
        }
    }
}

/// Where checks 3 to 5 run: the worktree, once it checked out.
enum Workdir<'a> {
    Usable(&'a Path),
    NotRecorded,
    Removed,
    Unavailable,
}

impl Workdir<'_> {
    /// The check for a recorded field that cannot be compared here, or `None` when it can.
    fn skipped<'a>(
        &'a self,
        check: CheckName,
        recorded: Option<&'a String>,
    ) -> Result<(&'a Path, &'a String), Check> {
        let (state, found) = match (recorded, self) {
            (None, Workdir::Removed) if check == CheckName::Branch => {
                (State::Unknown, REMOVED_BY_CLEANUP)
            }
            (None, _) => (State::Unknown, "never recorded"),
            (Some(value), Workdir::Usable(dir)) => return Ok((dir, value)),
            (Some(_), Workdir::NotRecorded) => {
                (State::NotChecked, "the worktree was never recorded")
            }
            (Some(_), Workdir::Removed) => (State::NotChecked, WORKTREE_REMOVED),
            (Some(_), Workdir::Unavailable) => {
                (State::NotChecked, "the recorded worktree is not available")
            }
        };
        Err(entry(check, state, recorded, found.into()))
    }
}

/// Check 1: The repository exists and shares its common git directory with the worktree. Also returns the
/// repository's directory when it is a git repository, to ask it for its worktrees.
fn check_repository(
    git: &dyn Git,
    run: &Recorded,
    worktree: &Worktree,
) -> (Check, Option<PathBuf>) {
    let name = CheckName::Repository;
    let recorded = run.repository.as_ref();
    let Some(path) = recorded else {
        return (
            entry(name, State::Unknown, None, "never recorded".into()),
            None,
        );
    };
    let dir = PathBuf::from(path);
    if !dir.is_dir() {
        let found = "the directory does not exist".into();
        return (entry(name, State::Differs, recorded, found), None);
    }
    let common = match common_dir(git, &dir) {
        Ok(common) => common,
        Err(error) => {
            let found = format!("not a git repository: {}", git_error(&error));
            return (entry(name, State::Differs, recorded, found), None);
        }
    };
    let check = match worktree {
        Worktree::Git { common: theirs, .. } if same_dir(&common, theirs) => entry(
            name,
            State::Matches,
            recorded,
            format!(
                "shares the git directory {} with the worktree",
                display(&common)
            ),
        ),
        Worktree::Git { common: theirs, .. } => entry(
            name,
            State::Differs,
            recorded,
            format!(
                "its git directory is {}, the worktree's is {}",
                display(&common),
                display(theirs)
            ),
        ),
        Worktree::NotRecorded => entry(
            name,
            State::NotChecked,
            recorded,
            format!(
                "a git repository ({}); the worktree was never recorded",
                display(&common)
            ),
        ),
        Worktree::Removed => entry(
            name,
            State::NotChecked,
            recorded,
            format!(
                "a git repository ({}); {WORKTREE_REMOVED}",
                display(&common)
            ),
        ),
        Worktree::Missing | Worktree::NotGit(_) => entry(
            name,
            State::NotChecked,
            recorded,
            format!(
                "a git repository ({}); the recorded worktree is not available",
                display(&common)
            ),
        ),
    };
    (check, Some(dir))
}

/// Check 2: The worktree exists and is listed by the recorded repository, or by itself when the repository
/// is not usable. Returns whether the later checks can use it.
fn check_worktree(
    git: &dyn Git,
    run: &Recorded,
    worktree: &Worktree,
    repository: Option<&Path>,
) -> (Check, bool) {
    let name = CheckName::Worktree;
    let recorded = run.worktree.as_ref();
    let differs = |found: String| (entry(name, State::Differs, recorded, found), false);
    let dir = match worktree {
        Worktree::NotRecorded => {
            return (
                entry(name, State::Unknown, None, "never recorded".into()),
                false,
            );
        }
        Worktree::Removed => {
            return (
                entry(name, State::Unknown, None, REMOVED_BY_CLEANUP.into()),
                false,
            );
        }
        Worktree::Missing => return differs("the directory does not exist".into()),
        Worktree::NotGit(error) => return differs(format!("not a git worktree: {error}")),
        Worktree::Git { dir, .. } => dir,
    };
    let list_from = repository.unwrap_or(dir);
    match read(git, list_from, &["worktree", "list", "--porcelain"]) {
        Err(error) => differs(format!("git worktree list failed: {}", git_error(&error))),
        Ok(list) => {
            let listed = list
                .lines()
                .filter_map(|line| line.strip_prefix("worktree "))
                .any(|path| same_dir(Path::new(path), dir));
            if listed {
                let found = "exists and is listed by git worktree list".into();
                (entry(name, State::Matches, recorded, found), true)
            } else {
                differs("exists, but git worktree list does not list it".into())
            }
        }
    }
}

/// Check 3: The worktree is on the recorded branch.
fn check_branch(git: &dyn Git, run: &Recorded, workdir: &Workdir) -> Check {
    let name = CheckName::Branch;
    let recorded = run.branch.as_ref();
    let (dir, branch) = match workdir.skipped(name, recorded) {
        Ok(usable) => usable,
        Err(skipped) => return skipped,
    };
    let (state, found) = match read(git, dir, &["branch", "--show-current"]) {
        Err(error) => (
            State::Differs,
            format!("git branch failed: {}", git_error(&error)),
        ),
        Ok(current) if current.is_empty() => (
            State::Differs,
            "the worktree is not on a branch (a detached HEAD)".into(),
        ),
        Ok(current) if current == *branch => (State::Matches, format!("on {}", shown(&current))),
        Ok(current) => (State::Differs, format!("on {}", shown(&current))),
    };
    entry(name, state, recorded, found)
}

/// Check 4: The base commit is an ancestor of HEAD.
fn check_base_commit(git: &dyn Git, run: &Recorded, workdir: &Workdir) -> Check {
    let name = CheckName::BaseCommit;
    let recorded = run.base_commit.as_ref();
    let (dir, base) = match workdir.skipped(name, recorded) {
        Ok(usable) => usable,
        Err(skipped) => return skipped,
    };
    if !is_commit_id(base) {
        let found = "not a commit id (4 to 64 hexadecimal digits)".into();
        return entry(name, State::Differs, recorded, found);
    }
    let commit = format!("{base}^{{commit}}");
    let Ok(sha) = read(git, dir, &["rev-parse", "--verify", "--quiet", &commit]) else {
        let found = "not found in this repository, or the abbreviation is ambiguous".into();
        return entry(name, State::Differs, recorded, found);
    };
    let (state, found) = match read_status(git, dir, &["merge-base", "--is-ancestor", &sha, "HEAD"])
    {
        Ok(0) => (State::Matches, "an ancestor of HEAD".to_string()),
        Ok(1) => (State::Differs, "not an ancestor of HEAD".to_string()),
        Ok(code) => (
            State::Differs,
            format!("git merge-base --is-ancestor failed with status {code}"),
        ),
        Err(error) => (
            State::Differs,
            format!("git merge-base failed: {}", git_error(&error)),
        ),
    };
    entry(name, state, recorded, found)
}

/// Up to `LIST_LIMIT` lines, with a last line saying how many more there are.
fn capped(lines: Vec<String>) -> Vec<String> {
    let total = lines.len();
    let mut list: Vec<String> = lines.into_iter().take(LIST_LIMIT).collect();
    if total > LIST_LIMIT {
        list.push(format!("... and {} more", total - LIST_LIMIT));
    }
    list
}

/// Check 5: The working tree is clean. Returns the check and the uncommitted paths.
fn check_working_tree(git: &dyn Git, workdir: &Workdir) -> (Check, Vec<String>) {
    let name = CheckName::WorkingTree;
    let dir = match workdir {
        Workdir::Usable(dir) => dir,
        Workdir::NotRecorded => {
            let found = "the worktree was never recorded".into();
            return (entry(name, State::Unknown, None, found), Vec::new());
        }
        Workdir::Removed => {
            let found = WORKTREE_REMOVED.into();
            return (entry(name, State::Unknown, None, found), Vec::new());
        }
        Workdir::Unavailable => {
            let found = "the recorded worktree is not available".into();
            return (entry(name, State::NotChecked, None, found), Vec::new());
        }
    };
    match read(git, dir, &["--no-optional-locks", "status", "--porcelain"]) {
        Err(error) => {
            let found = format!("git status failed: {}", git_error(&error));
            (entry(name, State::Differs, None, found), Vec::new())
        }
        Ok(status) if status.is_empty() => (
            entry(name, State::Matches, None, "no uncommitted changes".into()),
            Vec::new(),
        ),
        Ok(status) => {
            let lines: Vec<String> = status.lines().map(|l| shown(l.trim_start())).collect();
            let found = format!("{} uncommitted paths", lines.len());
            (entry(name, State::Differs, None, found), capped(lines))
        }
    }
}

/// The commits of HEAD that no remote-tracking branch has, or why they are not known.
fn unpushed_commits(git: &dyn Git, dir: &Path) -> Result<Vec<String>, String> {
    let remotes = read(
        git,
        dir,
        &[
            "for-each-ref",
            "--count=1",
            "--format=%(refname)",
            "refs/remotes",
        ],
    )
    .map_err(|error| format!("git for-each-ref failed: {}", git_error(&error)))?;
    if remotes.is_empty() {
        return Err("the repository has no remote-tracking branches".into());
    }
    let limit = format!("--max-count={}", LIST_LIMIT + 1);
    let log = read(
        git,
        dir,
        &[
            "log",
            "--no-color",
            &limit,
            "--format=%h %s",
            "HEAD",
            "--not",
            "--remotes",
        ],
    )
    .map_err(|error| format!("git log failed: {}", git_error(&error)))?;
    let mut list: Vec<String> = log.lines().map(shown).collect();
    if list.len() > LIST_LIMIT {
        list.truncate(LIST_LIMIT);
        list.push("... and more".into());
    }
    Ok(list)
}

/// Runs the five checks of continuing a run. It only reads: no fetch, reset, clean, checkout, delete or
/// commit. `git status` takes no optional locks, and the fsmonitor hook and signature checks are off.
pub(crate) fn check(run: &Recorded, git: &dyn Git) -> Report {
    let worktree = Worktree::find(git, run);
    let (repository, repository_dir) = check_repository(git, run, &worktree);
    let (worktree_check, usable) = check_worktree(git, run, &worktree, repository_dir.as_deref());
    let workdir = match (&worktree, usable) {
        (Worktree::Git { dir, .. }, true) => Workdir::Usable(dir),
        (Worktree::NotRecorded, _) => Workdir::NotRecorded,
        (Worktree::Removed, _) => Workdir::Removed,
        _ => Workdir::Unavailable,
    };
    let branch = check_branch(git, run, &workdir);
    let base_commit = check_base_commit(git, run, &workdir);
    let (working_tree, changes) = check_working_tree(git, &workdir);
    let (unpushed, unpushed_unknown) = match &workdir {
        Workdir::Usable(dir) => match unpushed_commits(git, dir) {
            Ok(list) => (list, None),
            Err(why) => (Vec::new(), Some(why)),
        },
        _ => (Vec::new(), None),
    };

    let checks = vec![
        repository,
        worktree_check,
        branch,
        base_commit,
        working_tree,
    ];
    let consistent = checks.iter().all(|check| check.state != State::Differs);
    let advisory = (run.build_awaits_ticket && !changes.is_empty()).then(|| {
        format!(
            "Build has uncommitted changes and no ticket in progress. Identify the ticket for these changes and mark it in progress with `jidoka run update {} --ticket-status \"<ref>=in-progress\"` before continuing.",
            run.id
        )
    });
    Report {
        run: run.id.clone(),
        consistent,
        exit_code: if consistent { 0 } else { DIFFERS_EXIT },
        checks,
        changes,
        unpushed,
        unpushed_unknown,
        advisory,
    }
}

pub(crate) fn render(report: &Report) -> String {
    let mut out = format!(
        "Run {}: {}\n",
        report.run,
        if report.consistent {
            "the recorded state matches the repository"
        } else {
            "the recorded state differs from the repository"
        }
    );
    for check in &report.checks {
        let recorded = check
            .recorded
            .as_deref()
            .map(|value| format!(" (recorded {value})"))
            .unwrap_or_default();
        out.push_str(&format!(
            "  {:<12} {:<13} {}{}\n",
            check.state.label(),
            check.check.label(),
            check.found,
            recorded
        ));
    }
    if !report.changes.is_empty() {
        out.push_str("Uncommitted changes:\n");
        for line in &report.changes {
            out.push_str(&format!("  {line}\n"));
        }
    }
    if !report.unpushed.is_empty() {
        out.push_str("Commits not pushed (as of the last fetch):\n");
        for line in &report.unpushed {
            out.push_str(&format!("  {line}\n"));
        }
    }
    if let Some(why) = &report.unpushed_unknown {
        out.push_str(&format!("Commits not pushed: not known, {why}\n"));
    }
    if let Some(advisory) = &report.advisory {
        out.push_str(&format!("Advisory: {advisory}\n"));
    }
    out
}

/// `jidoka run check <run-id>`: compares the run's recorded workspace with the repository. It only reads.
/// The exit status is 0 when nothing differs, 2 when something does, and 1 for a problem.
pub(crate) struct CheckCommand;

impl crate::cli::Command for CheckCommand {
    /// The run id, and whether to print JSON.
    type Options = (String, bool);
    type Outcome = Report;

    fn parse(words: &[&str]) -> Result<Self::Options, Box<dyn std::error::Error>> {
        let (id, options) = crate::cli::split_first(words);
        let json = parse_options(options).map_err(crate::cli::usage_error)?;
        crate::client::check_run_id(id)?;
        Ok((id.to_owned(), json))
    }

    fn run((id, _): &Self::Options) -> Result<Report, Box<dyn std::error::Error>> {
        let run = crate::client::get_run(id)?;
        Ok(check(&Recorded::from(run), &crate::git::ReadOnlyGit))
    }

    fn render(
        &(_, json): &Self::Options,
        report: Report,
    ) -> Result<crate::cli::Output, Box<dyn std::error::Error>> {
        let exit_code = report.exit_code;
        Ok(
            crate::cli::Output::json_or_text(json, &report, || render(&report))?
                .with_exit_code(exit_code),
        )
    }
}

#[cfg(test)]
mod tests;
