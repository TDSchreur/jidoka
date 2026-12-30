//! Gates: the conditions a run must meet before it may leave a Stage.
//!
//! The CLI owns them (ADR-0001), and an accepted exit carries their evidence (ADR-0019).
//!
//! The gate interface is what this module re-exports. Behind it each job has its own module:
//!
//! - `request`: the requests of `jidoka run gate` and `jidoka run advance` and their options;
//! - `local`: recording gate results and evaluating the exit gates the record and the worktree decide;
//! - `review_selection`: which Reviews apply to the paths the run changed;
//! - `ci`: the live CI check that lets a run leave Finish;
//! - `verify`: running the project's verification command for `verified` and `tickets-verified`.
//!
//! [`accepted_exit`] puts the local and live evaluations together for an advance. Where an accepted exit
//! leads, and what its Stage exit records, is decided by [`Run::leave`] alone.

mod ci;
mod local;
mod request;
mod review_selection;
#[cfg(test)]
mod tests;
mod verify;

pub(crate) use local::{
    AssessmentPurpose, assess_local, latest_ticket_verification, record,
    require_ticket_verification,
};
pub(crate) use request::{AdvanceCommand, AdvanceRequest, GateCommand, Record};
pub(crate) use review_selection::ReviewSelection;
pub(crate) use verify::{TAIL_LINES, shortened};

use crate::{
    git::Git,
    pr::host::{PrHost, unsupported_ci},
    run::{Exit, Run},
    stages::Gate,
};
use local::LocalAssessment;
use std::cell::Cell;

/// The remedy `advance` names for this gate, which fails either on open Findings or on no recorded pass.
const RECORD_OR_RESOLVE_FINDINGS: &str = "record `jidoka run gate <id> no-actionable-findings pass` once no Finding is open; resolve open Findings with `jidoka run update <id> --finding-status <finding-id>=<fixed|dismissed|deferred>[:<reason>]` or start it with `jidoka run rework`";

/// Evaluates the exit gates of the current Stage and returns their evidence as an accepted exit.
///
/// Live CI is included when the gates name it, unless the pull request's host has no CI Jidoka reads. Where the
/// exit leads is for [`Run::leave`] to decide.
///
/// # Errors
///
/// Returns a message naming each failing gate and its remedy, or why CI has not passed. `ci_seen` receives
/// what the live check saw.
fn accepted_exit(
    run: &Run,
    git: &dyn Git,
    host: &dyn PrHost,
    ci_seen: &Cell<Option<CiSeen>>,
) -> Result<Exit, String> {
    exit_with(
        run,
        git,
        CiCheck::Live {
            host,
            seen: ci_seen,
        },
    )
}

/// The head and CI outcome the live check saw, left for the caller to record even when the gate refuses.
type CiSeen = (String, crate::pr::wait::Outcome);

/// How an exit from Finish settles the CI gate.
#[derive(Clone, Copy)]
enum CiCheck<'a> {
    /// Check the pull request's CI live.
    Live {
        host: &'a dyn PrHost,
        seen: &'a Cell<Option<CiSeen>>,
    },
    /// Skip only the CI outcome, for the given reason.
    ///
    /// The pull request's state and head are still checked, and every other gate still applies.
    Skip {
        host: &'a dyn PrHost,
        reason: &'a str,
    },
}

/// [`accepted_exit`] with the CI outcome either checked live or skipped.
fn exit_with(run: &Run, git: &dyn Git, ci_check: CiCheck) -> Result<Exit, String> {
    let LocalAssessment {
        transition,
        evaluations: gates,
        reviews,
        candidate,
    } = assess_local(run, git, AssessmentPurpose::Advance);
    let transition = transition?;
    let failures: Vec<_> = gates
        .iter()
        .filter_map(|gate| {
            gate.reason
                .as_ref()
                .map(|reason| gate_failure(run, gate.name, reason))
        })
        .collect();
    if !failures.is_empty() {
        return Err(format!("Cannot advance:\n{}", failures.join("\n")));
    }
    if let Some(Ok(before)) = candidate
        && run.worktree_head(git)? != before
    {
        return Err("The worktree HEAD changed while checking gates; try again".into());
    }

    let has_ci_gate = transition.gates.contains(&Gate::CiPassed);
    let ci_failure = |reason: String| {
        format!(
            "Cannot advance:\n{}",
            gate_failure(run, Gate::CiPassed, &reason)
        )
    };
    // A pull request on a host whose CI Jidoka cannot read, such as Forgejo (ADR-0055), skips the CI outcome
    // by itself, recorded with that reason like `--skip-ci`.
    let ci_check = match (ci_check, run.pr.as_deref().and_then(unsupported_ci)) {
        (CiCheck::Live { host, .. }, Some(reason)) if has_ci_gate => CiCheck::Skip { host, reason },
        (ci_check, _) => ci_check,
    };
    if let CiCheck::Skip { host, reason } = ci_check {
        if !has_ci_gate {
            return Err("--skip-ci only applies when leaving Finish".into());
        }
        return Ok(Exit::CiSkipped {
            gates,
            skipped_checks: skipped_snapshot_of(reviews),
            head: ci::open_at_head(run, git, host).map_err(ci_failure)?,
            reason: reason.to_owned(),
        });
    }
    let ci = if let (true, CiCheck::Live { host, seen }) = (has_ci_gate, ci_check) {
        Some(ci::ci_passed(run, git, host, seen).map_err(ci_failure)?)
    } else {
        None
    };
    Ok(Exit::Accepted {
        gates,
        skipped_checks: skipped_snapshot_of(reviews),
        ci,
    })
}

fn skipped_snapshot_of(reviews: ReviewSelection) -> Vec<crate::run::SkippedReview> {
    match reviews {
        ReviewSelection::Selected { selection, .. } => {
            review_selection::skipped_snapshot(&selection)
        }
        ReviewSelection::NotApplicable | ReviewSelection::Unavailable(_) => Vec::new(),
    }
}

fn gate_failure(run: &Run, gate: Gate, reason: &str) -> String {
    format!(
        "{}: {reason}; {}",
        gate.name(),
        gate.remedy().replace("<id>", &run.id)
    )
}

impl Gate {
    /// What to do so that this gate passes, with `<id>` standing for the run id.
    fn remedy(self) -> &'static str {
        match self {
            Self::TicketsDone => {
                r#"list tickets with `jidoka run update <id> --ticket "<ref> <title>"` and mark them done with `--ticket-status <ref>=done`, or declare `--unticketed`"#
            }
            Self::Verified => {
                "commit the candidate and run `jidoka run gate <id> verified`, which runs the project's verification command from .jidoka/jidoka.toml"
            }
            Self::TicketsVerified => {
                "mark the listed ticket in progress or declare unticketed work, commit it, then run `jidoka run gate <id> tickets-verified`, which runs the project's verification command from .jidoka/jidoka.toml"
            }
            Self::ChecksRecorded => {
                "record each result with `jidoka run gate <id> checks-recorded pass --check <name>`"
            }
            Self::NoActionableFindings => RECORD_OR_RESOLVE_FINDINGS,
            Self::FinishSummary => "record `jidoka run update <id> --summary finish=<text>`",
            Self::NoOpenFindings => {
                "in Build during a Rework, commit the fix and mark each with `jidoka run update <id> --finding-status <finding-id>=fixed`; in Finish, start a Rework for them with `jidoka run rework <id> [--to <build|define>] --finding <finding-id>=<wording|behavior> ...` (jidoka-fast returns to build only), or close each with `jidoka run update <id> --finding-status <finding-id>=<dismissed|deferred>:<reason>`"
            }
            Self::CiPassed => "open the pull request and pass CI; run `jidoka pr wait <id>`",
        }
    }
}

fn require(condition: bool, reason: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(reason.to_string())
    }
}
