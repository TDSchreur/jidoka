//! `jidoka run cleanup`: removes the worktree and local branch of a Run whose pull request merged, and only
//! when no work would be lost. With `--discard` it also removes the worktree and branch of a Run whose pull
//! request did not merge (none recorded, or closed), refusing to lose work unless `--force` is given. The
//! remote branch is never touched.

use crate::{
    git::{self, Git, Worktree, first_line, valid_branch_name},
    pr::host::{PrHost, ToolProblem},
    pr::state::PrState,
    run::check::canonical_dir,
    run::inspect::shown,
    run::lifecycle::{DISCARDED_WORKSPACE, LifecycleRequest},
};
use std::path::{Path, PathBuf};

/// What the Run records about its workspace.
#[derive(Clone, Debug, Default)]
pub(crate) struct Recorded {
    pub(crate) id: String,
    pub(crate) repository: Option<String>,
    pub(crate) worktree: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) pr: Option<String>,
    /// The URL of a recorded pull request that merged during a Rework without its fixes (ADR-0044).
    pub(crate) merged_during_rework: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Removed,
    /// Nothing was left to remove.
    AlreadyGone,
    /// The path exists but git does not list it as a worktree, so it was not touched.
    LeftAlone,
    /// The Run no longer records it.
    NotRecorded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cleaned {
    pub(crate) worktree: Step,
    pub(crate) branch: Step,
}

impl Cleaned {
    /// Whether the Run still records something, so its context has to be cleared.
    pub(crate) fn needs_update(self) -> bool {
        self.worktree != Step::NotRecorded || self.branch != Step::NotRecorded
    }
}

/// What `jidoka run cleanup` is asked to remove.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The run's pull request merged and nothing may be lost.
    Merged,
    /// The run's pull request did not merge. Uncommitted changes and unpushed commits are lost only with `force`.
    Discard { force: bool },
}

/// Reads the options after the run id: `--discard`, and `--force` together with it.
pub(crate) fn parse_options(options: &[&str]) -> Result<Mode, String> {
    let (mut discard, mut force) = (false, false);
    for option in options {
        match *option {
            "--discard" => discard = true,
            "--force" => force = true,
            other => return Err(format!("Unknown option: {other}")),
        }
    }
    match (discard, force) {
        (false, false) => Ok(Mode::Merged),
        (true, force) => Ok(Mode::Discard { force }),
        (false, true) => Err("`--force` only works together with `--discard`".to_string()),
    }
}

fn refuse<T>(message: impl Into<String>) -> Result<T, ToolProblem> {
    Err(ToolProblem(message.into()))
}

fn git_problem(what: &str, error: &str) -> ToolProblem {
    ToolProblem(format!("`git {what}` failed: {}", shown(first_line(error))))
}

/// Removes the Run's worktree and local branch when its pull request is merged (or, with `Mode::Discard`, is
/// not open) and nothing would be lost. Every refusal comes before anything is removed. `cwd` is where the
/// command runs.
#[expect(
    clippy::too_many_lines,
    reason = "checks PR merge state, then removes worktree and branch with a step report for each"
)]
pub(crate) fn cleanup(
    run: &Recorded,
    host: &dyn PrHost,
    git: &dyn Git,
    cwd: &Path,
    mode: Mode,
) -> Result<Cleaned, ToolProblem> {
    if run.worktree.is_none() && run.branch.is_none() {
        return Ok(Cleaned {
            worktree: Step::NotRecorded,
            branch: Step::NotRecorded,
        });
    }
    if mode == Mode::Merged && run.pr.is_some() && run.pr == run.merged_during_rework {
        return refuse(
            "The pull request merged during a Rework without its fixes, so it does not show that the run's work is merged. Nothing was removed. Resume the run to open a follow-up pull request, or use `--discard` to remove the worktree and branch.",
        );
    }
    let pull_request = match (mode, run.pr.as_deref()) {
        (Mode::Merged, None) => {
            return refuse(
                "The run has no pull request recorded, so nothing shows its work is merged. Nothing was removed. To remove the worktree and branch anyway, use `--discard`.",
            );
        }
        (Mode::Discard { .. }, None) => None,
        (_, Some(url)) => Some(host.head(url)?),
    };
    if let Some(pull_request) = &pull_request {
        match (mode, pull_request.state) {
            (Mode::Merged, PrState::Merged)
            | (Mode::Discard { .. }, PrState::Merged | PrState::Closed) => {}
            (Mode::Merged, state) => {
                return refuse(format!(
                    "The pull request is not merged (it is {}). Nothing was removed. To remove the worktree and branch anyway, close the pull request and use `--discard`.",
                    state.label()
                ));
            }
            (Mode::Discard { .. }, PrState::Unknown) => {
                return refuse(
                    "The state of the pull request is unknown, so it cannot be told whether it is still open. Nothing was removed.",
                );
            }
            (Mode::Discard { .. }, state) => {
                return refuse(format!(
                    "The pull request is still {}. Close it first. Nothing was removed.",
                    state.label()
                ));
            }
        }
    }
    if mode == Mode::Merged && run.worktree.is_some() && run.branch.is_none() {
        return refuse(
            "The run records a worktree but no branch, so nothing ties that worktree to the pull request. Nothing was removed.",
        );
    }
    let Some(repository) = run.repository.as_deref() else {
        return refuse("The run records no repository. Nothing was removed.");
    };
    let repository = Path::new(repository);
    if repository.is_relative()
        || run
            .worktree
            .as_deref()
            .is_some_and(|w| Path::new(w).is_relative())
    {
        return refuse(
            "The recorded repository or worktree path is relative, so it cannot be told apart from the current directory. Nothing was removed.",
        );
    }
    // The pull request must come from the branch the run recorded, or its merge says nothing about that branch.
    let head = match run.branch.as_deref() {
        None => None,
        Some(branch) => {
            if !valid_branch_name(branch) {
                return refuse("The recorded branch name is not valid. Nothing was removed.");
            }
            // Only a merge says anything about the branch; a discard rests on the work check below.
            match (mode, pull_request.as_ref()) {
                (Mode::Merged, Some(pull_request)) if pull_request.branch != branch => {
                    return refuse(format!(
                        "The pull request comes from branch {}, not the run's branch {}. Nothing was removed.",
                        shown(&pull_request.branch),
                        shown(branch)
                    ));
                }
                (Mode::Merged, pull_request) => pull_request,
                (Mode::Discard { .. }, _) => None,
            }
        }
    };
    let force = matches!(mode, Mode::Discard { force: true });

    // Is the worktree still registered with the repository? `listed` is the path as git printed it.
    let entries = worktrees(git, repository)?;
    let own = match run.worktree.as_deref() {
        None => None,
        Some(path) => {
            let wanted = resolved(Path::new(path));
            entries
                .iter()
                .find(|entry| resolved(Path::new(&entry.path)) == wanted)
        }
    };
    if let Some(entry) = own.filter(|entry| entry.locked) {
        return refuse(format!(
            "The worktree {} is locked. Unlock it yourself first. Nothing was removed.",
            shown(&entry.path)
        ));
    }
    if let Some(branch) = run.branch.as_deref()
        && entries
            .iter()
            .filter(|entry| Some(*entry) != own)
            .any(|entry| entry.branch.as_deref() == Some(branch))
    {
        return refuse(format!(
            "The branch {} is checked out in another worktree (the main checkout included). Nothing was removed.",
            shown(branch)
        ));
    }
    let worktree = run
        .worktree
        .as_deref()
        .zip(own)
        .map(|(path, entry)| Target {
            path,
            listed: entry.path.clone(),
            real: canonical_dir(Path::new(path)),
        });
    if let Some(Target {
        path,
        real: Some(real),
        ..
    }) = &worktree
    {
        if canonical_dir(cwd).is_some_and(|here| here.starts_with(real)) {
            return refuse(format!(
                "You are inside the worktree {}. Run the command from the main checkout. Nothing was removed.",
                shown(path)
            ));
        }
        if let Some(branch) = run.branch.as_deref() {
            let on = git.git(Path::new(path), &["symbolic-ref", "-q", "HEAD"]);
            if on.as_deref().ok() != Some(format!("refs/heads/{branch}").as_str()) {
                let reason = match &on {
                    Err(error) if !error.trim().is_empty() => {
                        format!(" Git said: {}", shown(first_line(error)))
                    }
                    _ => String::new(),
                };
                return refuse(format!(
                    "The worktree {} is not on the recorded branch {} (it is detached or on another branch). Nothing was removed.{reason}",
                    shown(path),
                    shown(branch)
                ));
            }
        }
        let status = git
            .git(Path::new(path), &["status", "--porcelain"])
            .map_err(|e| git_problem("status", &e))?;
        if !status.is_empty() && !force {
            let hint = match mode {
                Mode::Merged => "Commit or discard them yourself.",
                Mode::Discard { .. } => "Commit them, or use `--force` to lose them.",
            };
            return refuse(format!(
                "The worktree has uncommitted changes. {hint} Nothing was removed.\n{}",
                shown(&status)
            ));
        }
    }

    // The branch may only go when it holds nothing the merged pull request lacks.
    let branch_exists = match run.branch.as_deref() {
        None => false,
        Some(branch) => {
            let reference = format!("refs/heads/{branch}");
            git.status(
                repository,
                &["rev-parse", "--verify", "--quiet", &reference],
            )
            .map_err(|e| git_problem("rev-parse", &e))?
                == 0
        }
    };
    let mut checked = None;
    if let (true, Some(branch)) = (branch_exists, run.branch.as_deref()) {
        let reference = format!("refs/heads/{branch}");
        let local = git
            .git(repository, &["rev-parse", &reference])
            .map_err(|e| git_problem("rev-parse", &e))?;
        if let Some(head) = &head {
            let merged = &head.commit;
            if !local.eq_ignore_ascii_case(merged) {
                return refuse(format!(
                    "The local branch {} is at {local}, but the merged pull request ended at {merged}. It may hold commits that were never pushed. Nothing was removed.",
                    shown(branch)
                ));
            }
        } else if !force {
            let unpushed = git
                .git(
                    repository,
                    &["rev-list", "--oneline", &reference, "--not", "--remotes"],
                )
                .map_err(|e| git_problem("rev-list", &e))?;
            if !unpushed.is_empty() {
                return refuse(format!(
                    "The local branch {} has commits that no remote branch has (as of the last fetch). Push them, or use `--force` to lose them. Nothing was removed.\n{}",
                    shown(branch),
                    shown(&unpushed)
                ));
            }
        }
        checked = Some(local);
    }

    let mut cleaned = Cleaned {
        worktree: match run.worktree.as_deref() {
            None => Step::NotRecorded,
            // A directory git does not list is not ours to remove.
            Some(path) if worktree.is_none() && Path::new(path).exists() => Step::LeftAlone,
            Some(_) => Step::AlreadyGone,
        },
        branch: if run.branch.is_some() {
            Step::AlreadyGone
        } else {
            Step::NotRecorded
        },
    };
    if let Some(Target { listed, .. }) = worktree {
        // Only a forced discard may remove a worktree that has uncommitted changes.
        let remove: &[&str] = if force {
            &["worktree", "remove", "--force", "--", &listed]
        } else {
            &["worktree", "remove", "--", &listed]
        };
        git.git(repository, remove)
            .map_err(|e| git_problem("worktree remove", &e))?;
        // The pre-checks already ran, so this re-list only guards against a race since then.
        if worktrees(git, repository)?
            .iter()
            .any(|entry| entry.path == listed)
        {
            return refuse(format!(
                "Git still lists the worktree {} after removing it (is it locked?). The branch was kept.",
                shown(&listed)
            ));
        }
        cleaned.worktree = Step::Removed;
    }
    // The pre-checks already ran, so this re-check only guards against a race since then.
    if let Some(branch) = run.branch.as_deref().filter(|_| checked.is_some())
        && worktrees(git, repository)?
            .iter()
            .any(|entry| entry.branch.as_deref() == Some(branch))
    {
        return refuse(format!(
            "The branch {} is still checked out in a worktree. The branch was kept.",
            shown(branch)
        ));
    }
    if let (Some(oid), Some(branch)) = (checked, run.branch.as_deref()) {
        // Deleting only at the checked commit keeps a branch that moved since the check.
        let reference = format!("refs/heads/{branch}");
        git.git(repository, &["update-ref", "-d", &reference, &oid])
            .map_err(|e| git_problem("update-ref -d", &e))?;
        cleaned.branch = Step::Removed;
    }
    Ok(cleaned)
}

/// The run's worktree as git lists it.
struct Target<'a> {
    /// The path the run recorded.
    path: &'a str,
    /// The path as git printed it.
    listed: String,
    /// The path on disk, when it exists.
    real: Option<PathBuf>,
}

/// Every worktree git lists, the main checkout included.
fn worktrees(git: &dyn Git, repository: &Path) -> Result<Vec<Worktree>, ToolProblem> {
    git::worktrees(git, repository).map_err(|e| git_problem("worktree list", &e))
}

/// `path` with its nearest existing ancestor canonicalised and the missing components appended, so a path
/// that no longer exists still compares equal to its listed form behind a symlinked parent.
fn resolved(path: &Path) -> PathBuf {
    let mut missing = Vec::new();
    let mut here = path;
    loop {
        if let Some(real) = canonical_dir(here) {
            return missing.iter().rev().fold(real, |acc, part| acc.join(part));
        }
        match (here.parent(), here.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name);
                here = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

pub(crate) fn render(run: &Recorded, cleaned: Cleaned) -> String {
    let shown_or = |value: &Option<String>| value.as_deref().map(shown).unwrap_or_default();
    let worktree = shown_or(&run.worktree);
    let branch = shown_or(&run.branch);
    let mut text = String::new();
    if cleaned.worktree != Step::Removed && cleaned.branch != Step::Removed {
        if cleaned.worktree == Step::LeftAlone {
            text.push_str("Nothing was removed.\n");
        } else {
            text.push_str(&format!("Run {} is already clean.\n", run.id));
        }
    }
    match cleaned.worktree {
        Step::Removed => text.push_str(&format!("Removed worktree {worktree}\n")),
        Step::AlreadyGone => text.push_str(&format!("Worktree {worktree} was already gone\n")),
        Step::LeftAlone => text.push_str(&format!(
            "Worktree {worktree} exists but git does not list it as a worktree, so it was left alone (not removed)\n"
        )),
        Step::NotRecorded => {}
    }
    match cleaned.branch {
        Step::Removed => text.push_str(&format!(
            "Deleted local branch {branch} (the remote branch is untouched)\n"
        )),
        Step::AlreadyGone => text.push_str(&format!("Local branch {branch} was already gone\n")),
        Step::LeftAlone | Step::NotRecorded => {}
    }
    text
}

/// `jidoka run cleanup <run-id>`: removes the run's worktree and local branch, then clears them from the run.
///
/// The run's pull request must have merged, unless `--discard` is given. It refuses, removing nothing, when
/// work could be lost.
pub(crate) struct CleanupCommand;

/// What `run cleanup` removed, and whether the run could be told; a failure there is reported after the removal.
pub(crate) struct CleanupOutcome {
    recorded: Recorded,
    cleaned: Cleaned,
    reported: Result<(), String>,
}

impl crate::cli::Command for CleanupCommand {
    type Options = (String, Mode);
    type Outcome = CleanupOutcome;

    fn parse(words: &[&str]) -> Result<Self::Options, Box<dyn std::error::Error>> {
        let (id, options) = crate::cli::split_first(words);
        crate::client::check_run_id(id)?;
        let mode = parse_options(options).map_err(crate::cli::usage_error)?;
        Ok((id.to_owned(), mode))
    }

    fn run(&(ref id, mode): &Self::Options) -> Result<CleanupOutcome, Box<dyn std::error::Error>> {
        let run = crate::client::get_run(id)?;
        let previously_discarded = run.activity.as_deref() == Some(DISCARDED_WORKSPACE);
        let recorded = Recorded {
            id: id.clone(),
            repository: run.repository,
            worktree: run.worktree,
            branch: run.branch,
            pr: run.pr,
            merged_during_rework: run.merged_during_rework.map(|merged| merged.url),
        };
        let cwd = std::env::current_dir()?;
        let cleaned = cleanup(
            &recorded,
            &crate::pr::host::real_hosts(),
            &git::RealGit,
            &cwd,
            mode,
        )
        .map_err(|problem| shown(&problem.0))?;
        let reported = match mode {
            Mode::Discard { .. } if cleaned.needs_update() || previously_discarded => {
                crate::client::send_lifecycle(
                    id,
                    &LifecycleRequest::WorkspaceDiscarded {
                        worktree: recorded.worktree.clone(),
                        branch: recorded.branch.clone(),
                    },
                )
            }
            Mode::Merged if cleaned.needs_update() => crate::client::send_lifecycle(
                id,
                &LifecycleRequest::WorkspaceCleanedUp {
                    worktree: recorded.worktree.clone(),
                    branch: recorded.branch.clone(),
                },
            ),
            _ => Ok(()),
        };
        Ok(CleanupOutcome {
            recorded,
            cleaned,
            reported,
        })
    }

    fn render(
        _: &Self::Options,
        outcome: CleanupOutcome,
    ) -> Result<crate::cli::Output, Box<dyn std::error::Error>> {
        let output = crate::cli::Output::text(render(&outcome.recorded, outcome.cleaned));
        Ok(match outcome.reported {
            Ok(()) => output,
            Err(error) => output.failed(error),
        })
    }
}

#[cfg(test)]
mod tests;
