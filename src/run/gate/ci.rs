//! CI evaluation: the live check of the pull request and its CI that lets a run leave Finish.

use super::require;
use crate::{
    git::Git,
    pr,
    pr::host::PrHost,
    run::{CiEvidence, CiOutcome, Run, updated_now},
};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

/// Allow the existing 90-second CI discovery grace period, including a final poll.
const CI_TIMEOUT: Duration = Duration::from_secs(95);

/// Reads the pull request once, without its CI, and returns the worktree HEAD it is open at.
///
/// This is what remains of [`ci_passed`] when the CI outcome is skipped.
///
/// # Errors
///
/// Returns why the pull request is not open at the worktree HEAD, or that it cannot be read, in which case
/// only a forced advance can leave Finish.
pub(super) fn open_at_head(run: &Run, git: &dyn Git, host: &dyn PrHost) -> Result<String, String> {
    let url = run.pr.as_deref().ok_or("No pull request is recorded")?;
    let commit = run.worktree_head(git)?;
    let head = host.head(url).map_err(|error| {
        format!(
            "Could not read the pull request: {}; to leave Finish without it, use `jidoka run advance {} --force --reason \"<text>\"`",
            error.0, run.id
        )
    })?;
    require_open_at(run, head.state, &head.commit, &commit)?;
    require_unchanged_head(run, git, &commit)?;
    Ok(commit)
}

fn require_open_at(
    run: &Run,
    state: pr::state::PrState,
    head: &str,
    commit: &str,
) -> Result<(), String> {
    let merged_early = run
        .merged_during_rework
        .as_ref()
        .is_some_and(|merged| run.pr.as_deref() == Some(merged.url.as_str()));
    let hint = if merged_early {
        format!(
            "it merged during a Rework without its fixes, so open a follow-up pull request with `jidoka pr open {}`",
            run.id
        )
    } else {
        format!(
            "if it merged, run `jidoka run sync {}` to reconcile the run",
            run.id
        )
    };
    require(
        state == pr::state::PrState::Open,
        &format!("Pull request is {}; {hint}", state.label()),
    )?;
    require(
        head == commit,
        "The pull request head does not match the worktree HEAD",
    )
}

fn require_unchanged_head(run: &Run, git: &dyn Git, commit: &str) -> Result<(), String> {
    require(
        run.worktree_head(git)? == commit,
        "The worktree HEAD changed while checking CI; try again",
    )
}

/// Watches the pull request's CI on the worktree HEAD until it has one outcome.
///
/// Returns it as evidence when CI passed or the project has no CI. Stores the head and outcome in `seen`
/// before any refusal, so the caller can record a red check this gate was the first to see.
pub(super) fn ci_passed(
    run: &Run,
    git: &dyn Git,
    host: &dyn PrHost,
    seen: &Cell<Option<super::CiSeen>>,
) -> Result<CiEvidence, String> {
    let url = run.pr.as_deref().ok_or("No pull request is recorded")?;
    let checked_at = updated_now().map_err(|error| format!("Could not read the time: {error}"))?;
    let commit = run.worktree_head(git)?;
    let options = pr::wait::Options {
        timeout: CI_TIMEOUT,
        pushed_head: None,
        ready_only: true,
        ..Default::default()
    };
    let clock = pr::wait::RealClock(Instant::now());
    let result = host
        .watch(url, &options, &clock, &mut |_| {}, &mut |_| {})
        .map_err(|error| format!("Could not check CI: {}", error.0))?;
    seen.set(Some((result.head.clone(), result.outcome)));
    require_open_at(run, result.state, &result.head, &commit)?;
    let outcome = match result.outcome {
        pr::wait::Outcome::Passed => CiOutcome::Passed,
        pr::wait::Outcome::NoCi => CiOutcome::NoCi,
        other => return Err(format!("CI outcome is {other:?}")),
    };
    require_unchanged_head(run, git, &commit)?;
    Ok(CiEvidence {
        head: commit,
        outcome,
        pr_status: pr::state::PrStatus {
            url: url.into(),
            state: result.state,
            reason: None,
            checked_at,
            worktree_unmerged: false,
        },
    })
}
