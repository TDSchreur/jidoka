//! Pull request state: whether a Run's pull request is open, a draft, merged or closed, read from its
//! Pull request host and kept on the Run so the dashboard can show it.

use crate::git::{Git, is_ancestor, is_commit_id};
use crate::pr::host::{PrHost, ToolProblem};
use crate::run::{LifecycleSource, PrResult, Run, RunStatus, RunStore, Stage};
use serde::{Deserialize, Serialize};
use std::{io, path::Path};

/// How long a state that can still change is trusted before the host is asked again.
pub(crate) const RECHECK_MS: u64 = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PrState {
    Open,
    Draft,
    Merged,
    Closed,
    /// The host could not be asked; the reason says why.
    Unknown,
}

impl PrState {
    /// How final the state is: on an equal check time only a higher rank replaces a recorded state.
    fn rank(self) -> u8 {
        match self {
            PrState::Merged => 2,
            PrState::Closed => 1,
            PrState::Open | PrState::Draft | PrState::Unknown => 0,
        }
    }

    /// How the state reads in a message.
    pub(crate) fn label(self) -> &'static str {
        match self {
            PrState::Open => "open",
            PrState::Draft => "a draft",
            PrState::Merged => "merged",
            PrState::Closed => "closed",
            PrState::Unknown => "unknown",
        }
    }
}

/// The state of the pull request at `url`, as last read. The dashboard records host results, including
/// results supplied by authenticated CLI clients, together with any resulting run transition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PrStatus {
    /// The pull request this state belongs to. A Run that records another pull request is read again.
    pub(crate) url: String,
    pub(crate) state: PrState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    /// When the host was asked, in milliseconds since the Unix epoch.
    pub(crate) checked_at: u64,
    /// For a merged pull request: whether the merge holds the run's worktree HEAD (ADR-0044).
    ///
    /// Only an observer of a run that had a Rework from Finish compares them (see `worktree_in_merge`); otherwise
    /// it is `Contained`.
    #[serde(default, skip_serializing_if = "WorktreeInMerge::is_contained")]
    pub(crate) worktree_in_merge: WorktreeInMerge,
}

/// Whether a merged pull request head holds the run's worktree HEAD, so a Rework's commits are in the merge.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WorktreeInMerge {
    /// The worktree HEAD is the merged head or one of its ancestors, or the heads were not compared.
    #[default]
    Contained,
    /// The worktree HEAD is neither the merged head nor one of its ancestors.
    Missing,
    /// The merged head, this commit, is not in the worktree and could not be fetched from origin to compare.
    Unfetched(String),
}

impl WorktreeInMerge {
    fn is_contained(&self) -> bool {
        *self == WorktreeInMerge::Contained
    }
}

impl PrStatus {
    /// Whether this state may replace `previous`: the one Pull request state rule.
    ///
    /// A state of another pull request always does; a merged state is never overwritten; an older check
    /// loses; on an equal check time only the same or a higher-ranked state (merged, then closed, then the
    /// rest) replaces.
    pub(crate) fn supersedes(&self, previous: &PrStatus) -> bool {
        if self.url != previous.url {
            return true;
        }
        if previous.state == PrState::Merged && self.state != PrState::Merged {
            return false;
        }
        match self.checked_at.cmp(&previous.checked_at) {
            std::cmp::Ordering::Greater => true,
            std::cmp::Ordering::Less => false,
            std::cmp::Ordering::Equal => {
                self.state == previous.state || self.state.rank() > previous.state.rank()
            }
        }
    }
}

/// Whether the stored state of a Run's pull request `url` should be read again at `now`.
fn due(status: Option<&PrStatus>, url: &str, now: u64) -> bool {
    match status {
        None => true,
        Some(status) if status.url != url => true,
        Some(status) if status.state == PrState::Merged => false,
        Some(status) => now.saturating_sub(status.checked_at) >= RECHECK_MS,
    }
}

/// The reason a run is blocked when its pull request was closed without merging.
pub(crate) const CLOSED_REASON: &str = "PR closed without merge";

/// Applies the lifecycle consequence of an observed merge or close.
///
/// A merge completes a run in Finish, unless it lacks the fixes of the run's Rework (see `rework_left_out`): then
/// it blocks the run and records the merge, which from then on never completes it (ADR-0044).
pub(crate) fn follow_up(run: &mut Run, status: &PrStatus, at: u64) -> Result<bool, String> {
    match (status.state, run.status) {
        (PrState::Merged, _) if run.merged_early(&status.url) => return Ok(false),
        (PrState::Merged, RunStatus::Running | RunStatus::Blocked) => {
            if let Some((rework, reason)) = rework_left_out(run, &status.worktree_in_merge) {
                run.block_merged_during_rework(&status.url, rework, &reason, at)?;
            } else if run.stage == Stage::Finish {
                run.leave(
                    crate::run::Exit::Merged {
                        url: status.url.clone(),
                    },
                    at,
                )?;
            } else {
                return Ok(false);
            }
        }
        (PrState::Closed, RunStatus::Running) => {
            run.block(CLOSED_REASON, LifecycleSource::PullRequest, at)?;
            run.activity = None;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// The Rework whose fixes a merge of the run's recorded pull request lacks, and why the run is blocked (ADR-0044).
///
/// That is so when the run is in Define, Build or Check during a Rework, or back in Finish after one while the
/// worktree HEAD is not in the merge or the merged head could not be fetched to check (`worktree`). `None` when
/// the merge carries the run's work.
pub(crate) fn rework_left_out(run: &Run, worktree: &WorktreeInMerge) -> Option<(u32, String)> {
    let rework = run.rework?;
    let reason = match (run.stage, worktree) {
        (Stage::Define | Stage::Build | Stage::Check, _)
        | (Stage::Finish, WorktreeInMerge::Missing) => {
            crate::run::merged_during_rework_reason(rework)
        }
        (Stage::Finish, WorktreeInMerge::Unfetched(commit)) => {
            crate::run::merged_head_unfetched_reason(rework, commit)
        }
        (Stage::Finish, WorktreeInMerge::Contained) => return None,
    };
    Some((rework, reason))
}

/// Whether an observer of a merge compares the merged head with the run's worktree HEAD.
///
/// It does only after a Rework that started in Finish (or done), whose commits may be missing from the merge.
fn compares_merged_head(run: &Run) -> bool {
    run.worktree.is_some()
        && run
            .rework_history
            .iter()
            .any(|rework| rework.from == Stage::Finish)
}

/// Whether the merged pull request head `merged` holds the worktree HEAD of `run`.
///
/// It is missing when it is neither that commit nor one of its ancestors. Checked only after a Rework from Finish;
/// a worktree git cannot read counts as contained. A merged head the worktree does not have yet, such as a merge
/// commit the host made when it updated the branch with its base, is fetched from origin first; when that fails
/// the merged head is `Unfetched`.
pub(crate) fn worktree_in_merge(run: &Run, merged: &str, git: &dyn Git) -> WorktreeInMerge {
    let (true, Some(worktree)) = (compares_merged_head(run), run.worktree.as_deref()) else {
        return WorktreeInMerge::Contained;
    };
    let Ok(head) = run.worktree_head(git) else {
        return WorktreeInMerge::Contained;
    };
    if head.eq_ignore_ascii_case(merged) {
        return WorktreeInMerge::Contained;
    }
    let dir = Path::new(worktree);
    if is_commit_id(merged) && !has_commit(git, dir, merged) {
        // Whether the fetch worked shows in whether the commit is there afterwards.
        let _ = git.git(
            dir,
            &[
                "-c",
                "credential.interactive=never",
                "fetch",
                "--quiet",
                "--no-tags",
                "origin",
                merged,
            ],
        );
        if !has_commit(git, dir, merged) {
            return WorktreeInMerge::Unfetched(merged.to_owned());
        }
    }
    if is_ancestor(git, dir, &head, merged) {
        WorktreeInMerge::Contained
    } else {
        WorktreeInMerge::Missing
    }
}

/// Whether the repository at `dir` has commit `commit`.
fn has_commit(git: &dyn Git, dir: &Path, commit: &str) -> bool {
    git.status(dir, &["cat-file", "-e", &format!("{commit}^{{commit}}")]) == Ok(0)
}

/// Reads the state of `run`'s pull request at `url`, and whether a merge holds the worktree HEAD. After a Rework
/// from Finish the state and the head come from one call to the host.
///
/// # Errors
///
/// Returns the host's problem when the pull request cannot be read.
fn read(
    host: &dyn PrHost,
    git: &dyn Git,
    run: &Run,
    url: &str,
) -> Result<(PrState, WorktreeInMerge), ToolProblem> {
    if !compares_merged_head(run) {
        return host
            .state(url)
            .map(|state| (state, WorktreeInMerge::Contained));
    }
    let head = host.head(url)?;
    let worktree = if head.state == PrState::Merged {
        worktree_in_merge(run, &head.commit, git)
    } else {
        WorktreeInMerge::Contained
    };
    Ok((head.state, worktree))
}

/// Says what a read state is and, when `changed`, what became of the run. `left_out` is why a merge that lacked
/// (or may lack) a Rework's fixes blocked the run instead of finishing it.
pub(crate) fn describe(state: PrState, changed: bool, left_out: Option<&str>) -> String {
    let mut text = format!("Pull request is {}.\n", state.label());
    if let (true, PrState::Merged, Some(reason)) = (changed, state, left_out) {
        text.push_str(&format!(
            "The run is blocked. {reason}\nResume the run (`jidoka run resume <id> --source <text>`) to open a follow-up pull request, or discard it with `jidoka run cleanup <id> --discard`.\n"
        ));
    } else if changed {
        text.push_str(match state {
            PrState::Merged => {
                "The run is finished. Run `jidoka run cleanup <id>` to remove its worktree.\n"
            }
            PrState::Closed => "The run is blocked: the pull request was closed without merging.\n",
            PrState::Open | PrState::Draft | PrState::Unknown => "",
        });
    }
    text
}

/// Reads the pull request of `run` from its host, stores the state and applies what it means for the run.
fn sync(
    store: &RunStore,
    host: &dyn PrHost,
    git: &dyn Git,
    run: &Run,
    url: &str,
    now: u64,
) -> io::Result<(PrStatus, PrResult)> {
    let (state, reason, worktree_in_merge) = match read(host, git, run, url) {
        Ok((state, worktree)) => (state, None, worktree),
        Err(ToolProblem(reason)) => (PrState::Unknown, Some(reason), WorktreeInMerge::Contained),
    };
    let status = PrStatus {
        url: url.into(),
        state,
        reason,
        checked_at: now,
        worktree_in_merge,
    };
    let result = store.record_pr_result(&run.id, status.clone())?;
    Ok((status, result))
}

/// Syncs one run now, whatever its stored state says. `None` when the run does not exist or records no pull request.
pub(crate) fn sync_run(
    store: &RunStore,
    host: &dyn PrHost,
    git: &dyn Git,
    id: &str,
    now: u64,
) -> io::Result<Option<(PrStatus, PrResult)>> {
    let Some(run) = store.list()?.into_iter().find(|run| run.id == id) else {
        return Ok(None);
    };
    let Some(url) = run.pr.clone() else {
        return Ok(None);
    };
    sync(store, host, git, &run, &url, now).map(Some)
}

/// One pass: syncs every Run whose pull request state is due. A problem is stored as unknown with its reason
/// and tried again on a later pass. Returns how many pull requests were read.
#[cfg(test)]
pub(crate) fn refresh(store: &RunStore, host: &dyn PrHost, now: u64) -> io::Result<usize> {
    refresh_with_clock(store, host, &crate::git::RealGit, || Ok(now))
}

pub(crate) fn refresh_live(
    store: &RunStore,
    host: &dyn PrHost,
    git: &dyn Git,
) -> io::Result<usize> {
    refresh_with_clock(store, host, git, crate::run::updated_now)
}

fn refresh_with_clock(
    store: &RunStore,
    host: &dyn PrHost,
    git: &dyn Git,
    clock: impl Fn() -> io::Result<u64>,
) -> io::Result<usize> {
    let mut checked = 0;
    for run in store.list()? {
        let Some(url) = run.pr.as_deref() else {
            continue;
        };
        let now = clock()?;
        if !due(run.pr_status.as_ref(), url, now) {
            continue;
        }
        sync(store, host, git, &run, url, now)?;
        checked += 1;
    }
    Ok(checked)
}

/// Where the CLI records a pull request state it read.
///
/// That is the Jidoka server, which applies it to the run, or a fake in tests.
pub(crate) trait PrStateRecorder {
    /// Records `status` for run `id` and returns whether the run changed.
    fn record_pr_state(&self, id: &str, status: &PrStatus) -> Result<bool, String>;
}

/// Records that the pull request `url` of run `id` was `state` at `checked_at`.
///
/// For a merge it also records whether it held the run's worktree HEAD (see `worktree_in_merge`). The server
/// applies what that means for the run (see `follow_up`), deciding from the run as it is now: the host may have
/// taken seconds to answer. Returns whether the run was changed.
///
/// # Errors
///
/// Returns the recorder's message when the state cannot be recorded.
pub(crate) fn apply<R: PrStateRecorder + ?Sized>(
    recorder: &R,
    id: &str,
    url: &str,
    state: PrState,
    worktree_in_merge: WorktreeInMerge,
    checked_at: u64,
) -> Result<bool, String> {
    let status = PrStatus {
        url: url.to_owned(),
        state,
        reason: None,
        checked_at,
        worktree_in_merge,
    };
    recorder.record_pr_state(id, &status)
}

/// `jidoka run sync <run-id> [--json]`: brings the run in line with its pull request's state.
///
/// It reads the state from the host: a merged pull request finishes the run, a closed one blocks it, and an open one changes
/// nothing.
pub(crate) struct RunSyncCommand;

/// What `run sync` read and whether the run changed.
pub(crate) struct Synced {
    url: String,
    state: PrState,
    changed: bool,
    /// Why the run was blocked instead of finished: the merge lacked, or may lack, a Rework's fixes.
    left_out: Option<String>,
}

impl crate::cli::Command for RunSyncCommand {
    /// The run id, and whether to print JSON.
    type Options = (String, bool);
    type Outcome = Synced;

    fn parse(words: &[&str]) -> Result<Self::Options, Box<dyn std::error::Error>> {
        let (id, options) = crate::cli::split_first(words);
        let json = crate::cli::parse_json_flag(options)?;
        crate::client::check_run_id(id)?;
        Ok((id.to_owned(), json))
    }

    fn run((id, _): &Self::Options) -> Result<Synced, Box<dyn std::error::Error>> {
        let run = crate::client::get_run(id)?;
        let Some(url) = run.pr.clone() else {
            return Err("The run has no pull request recorded. Record it with `jidoka run update <id> --pr <url>`.".into());
        };
        let checked_at = crate::run::updated_now()?;
        let (state, worktree) = read(
            &crate::pr::host::real_hosts(),
            &crate::git::RealGit,
            &run,
            &url,
        )
        .map_err(|problem| crate::run::inspect::shown(&problem.0))?;
        let changed = apply(
            &crate::client::ServerApi,
            id,
            &url,
            state,
            worktree.clone(),
            checked_at,
        )?;
        let left_out = (changed && state == PrState::Merged)
            .then(|| rework_left_out(&run, &worktree))
            .flatten()
            .map(|(_, reason)| reason);
        Ok(Synced {
            url,
            state,
            changed,
            left_out,
        })
    }

    fn render(
        (id, json): &Self::Options,
        synced: Synced,
    ) -> Result<crate::cli::Output, Box<dyn std::error::Error>> {
        let shown = serde_json::json!({
            "run": id,
            "pull_request": synced.url,
            "state": synced.state,
            "run_updated": synced.changed,
        });
        Ok(crate::cli::Output::json_or_text(*json, &shown, || {
            describe(synced.state, synced.changed, synced.left_out.as_deref())
        })?)
    }
}

#[cfg(test)]
mod tests;
