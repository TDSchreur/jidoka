//! The Stage graph per Workflow mode and the Gates that guard each exit, as data.
//!
//! The graph only says what may happen next and which Gates must hold first; recording and checking
//! Gate results is done elsewhere.

use crate::run::{Mode, RunStatus, Stage};
use serde::{Deserialize, Serialize};

/// A condition that must hold before a run may leave a Stage.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Gate {
    /// Every ticket is `done`.
    TicketsDone,
    /// The full verification passed on the head commit.
    Verified,
    /// Verification passed after each ticket, not only after the last one.
    TicketsVerified,
    /// Every applicable check has a recorded result.
    ChecksRecorded,
    /// The recorded checks left no actionable findings; otherwise the run starts a Rework.
    NoActionableFindings,
    /// Finish has a nonblank summary.
    FinishSummary,
    /// No Finding is open; checked automatically from the run's Findings.
    NoOpenFindings,
    /// CI passed on the pull request's head commit, or the project has no CI.
    CiPassed,
}

impl Gate {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::TicketsDone => "tickets-done",
            Self::Verified => "verified",
            Self::TicketsVerified => "tickets-verified",
            Self::ChecksRecorded => "checks-recorded",
            Self::NoActionableFindings => "no-actionable-findings",
            Self::FinishSummary => "finish-summary",
            Self::NoOpenFindings => "no-open-findings",
            Self::CiPassed => "ci-passed",
        }
    }
}

/// Where a run goes when it leaves a Stage.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Destination {
    Stage(Stage),
    /// The run is finished; its status becomes `done`.
    Done,
}

/// A legal move out of a Stage and the Gates that must pass before it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Transition {
    pub(crate) to: Destination,
    pub(crate) gates: &'static [Gate],
}

/// The Stages a mode goes through, in order.
pub(crate) fn stages(mode: Mode) -> &'static [Stage] {
    match mode {
        Mode::Fast => &[Stage::Define, Stage::Build, Stage::Finish],
        Mode::Balanced | Mode::Full => &[Stage::Define, Stage::Build, Stage::Check, Stage::Finish],
    }
}

/// Where a run in `stage` goes next, and the Gates that must pass first.
///
/// # Errors
///
/// Returns a message when the run is blocked or done, or when `stage` is not part of `mode`.
pub(crate) fn next(mode: Mode, stage: Stage, status: RunStatus) -> Result<Transition, String> {
    ensure_running(status)?;
    let order = stages(mode);
    let index = position(mode, stage)?;
    let to = order
        .get(index + 1)
        .map_or(Destination::Done, |next| Destination::Stage(*next));
    Ok(Transition {
        to,
        gates: exit_gates(mode, stage),
    })
}

/// The move from Check or Finish back to `to`, Build or Define, to act on open Findings.
///
/// `jidoka-fast` has no Check, so its Rework starts from Finish, and it returns to Build only (ADR-0052).
/// The cap on Reworks and what a return to Define requires are policies of the workflow and are not
/// enforced here.
///
/// # Errors
///
/// Returns a message when the run is blocked or done, when `stage` is not Check or Finish of `mode`, or
/// when `to` is not Build or Define, or is Define in `jidoka-fast`.
pub(crate) fn rework(
    mode: Mode,
    stage: Stage,
    status: RunStatus,
    to: Stage,
) -> Result<Transition, String> {
    if status == RunStatus::Blocked {
        return Err(
            "the run is blocked; resume it with `jidoka run resume` first, then start the Rework"
                .into(),
        );
    }
    // A done run can be taken back up from Finish; the run itself checks whether it still can (ADR-0044).
    if !(status == RunStatus::Done && stage == Stage::Finish) {
        ensure_running(status)?;
    }
    position(mode, stage)?;
    if !matches!(stage, Stage::Check | Stage::Finish) {
        return Err(format!(
            "Rework starts from check or finish, not {}",
            stage.name()
        ));
    }
    if !matches!(to, Stage::Build | Stage::Define) {
        return Err(format!(
            "a Rework returns to build or define, not {}",
            to.name()
        ));
    }
    if mode == Mode::Fast && to == Stage::Define {
        return Err("a jidoka-fast Rework returns to build only, not define; a follow-up that changes the spec needs a new jidoka-balanced run".into());
    }
    Ok(Transition {
        to: Destination::Stage(to),
        gates: &[],
    })
}

pub(crate) fn ensure_running(status: RunStatus) -> Result<(), String> {
    match status {
        RunStatus::Running => Ok(()),
        RunStatus::Blocked => {
            Err("the run is blocked; resume it before changing stage".to_string())
        }
        RunStatus::Done => Err("the run is done".to_string()),
    }
}

fn position(mode: Mode, stage: Stage) -> Result<usize, String> {
    stages(mode)
        .iter()
        .position(|candidate| *candidate == stage)
        .ok_or_else(|| format!("{} has no {} stage", mode.name(), stage.name()))
}

fn exit_gates(mode: Mode, stage: Stage) -> &'static [Gate] {
    match (mode, stage) {
        (_, Stage::Define) => &[],
        (Mode::Fast, Stage::Build) => &[Gate::TicketsDone, Gate::Verified, Gate::NoOpenFindings],
        (Mode::Balanced, Stage::Build) => &[Gate::TicketsDone],
        (Mode::Full, Stage::Build) => &[Gate::TicketsDone, Gate::TicketsVerified],
        (_, Stage::Check) => &[
            Gate::ChecksRecorded,
            Gate::NoActionableFindings,
            Gate::Verified,
        ],
        (_, Stage::Finish) => &[Gate::FinishSummary, Gate::NoOpenFindings, Gate::CiPassed],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNNING: RunStatus = RunStatus::Running;

    fn walk(mode: Mode) -> Vec<Stage> {
        let mut path = vec![Stage::Define];
        while let Destination::Stage(next_stage) =
            next(mode, *path.last().unwrap(), RUNNING).unwrap().to
        {
            path.push(next_stage);
        }
        path
    }

    #[test]
    fn each_mode_walks_its_own_stages_and_ends_in_done() {
        assert_eq!(
            walk(Mode::Fast),
            [Stage::Define, Stage::Build, Stage::Finish]
        );
        for mode in [Mode::Balanced, Mode::Full] {
            assert_eq!(
                walk(mode),
                [Stage::Define, Stage::Build, Stage::Check, Stage::Finish]
            );
        }
        for mode in [Mode::Fast, Mode::Balanced, Mode::Full] {
            let last = *stages(mode).last().unwrap();
            let end = next(mode, last, RUNNING).unwrap();
            assert_eq!(end.to, Destination::Done);
        }
    }

    #[test]
    fn fast_has_no_check_stage() {
        let error = next(Mode::Fast, Stage::Check, RUNNING).unwrap_err();
        assert!(error.contains("jidoka-fast has no check stage"), "{error}");
        let error = rework(Mode::Fast, Stage::Check, RUNNING, Stage::Build).unwrap_err();
        assert!(error.contains("jidoka-fast has no check stage"), "{error}");
    }

    #[test]
    fn a_fast_rework_returns_from_finish_to_build_only() {
        for status in [RUNNING, RunStatus::Done] {
            let back = rework(Mode::Fast, Stage::Finish, status, Stage::Build).unwrap();
            assert_eq!(back.to, Destination::Stage(Stage::Build));
            let error = rework(Mode::Fast, Stage::Finish, status, Stage::Define).unwrap_err();
            assert!(
                error.contains("a jidoka-fast Rework returns to build only, not define"),
                "{error}"
            );
        }
        let error = rework(Mode::Fast, Stage::Build, RUNNING, Stage::Build).unwrap_err();
        assert!(
            error.contains("Rework starts from check or finish"),
            "{error}"
        );
    }

    #[test]
    fn build_gates_differ_by_mode() {
        let gates = |mode| next(mode, Stage::Build, RUNNING).unwrap().gates;
        assert_eq!(
            gates(Mode::Fast),
            [Gate::TicketsDone, Gate::Verified, Gate::NoOpenFindings]
        );
        assert_eq!(gates(Mode::Balanced), [Gate::TicketsDone]);
        assert_eq!(
            gates(Mode::Full),
            [Gate::TicketsDone, Gate::TicketsVerified]
        );
    }

    #[test]
    fn check_and_finish_are_guarded() {
        for mode in [Mode::Balanced, Mode::Full] {
            let check = next(mode, Stage::Check, RUNNING).unwrap();
            assert_eq!(check.to, Destination::Stage(Stage::Finish));
            assert_eq!(
                check.gates,
                [
                    Gate::ChecksRecorded,
                    Gate::NoActionableFindings,
                    Gate::Verified
                ]
            );
        }
        for mode in [Mode::Fast, Mode::Balanced, Mode::Full] {
            assert_eq!(
                next(mode, Stage::Finish, RUNNING).unwrap().gates,
                [Gate::FinishSummary, Gate::NoOpenFindings, Gate::CiPassed]
            );
        }
        for mode in [Mode::Fast, Mode::Balanced, Mode::Full] {
            assert!(next(mode, Stage::Define, RUNNING).unwrap().gates.is_empty());
        }
    }

    #[test]
    fn rework_returns_from_check_or_finish_to_build_or_define() {
        for mode in [Mode::Balanced, Mode::Full] {
            for stage in [Stage::Check, Stage::Finish] {
                for to in [Stage::Build, Stage::Define] {
                    let back = rework(mode, stage, RUNNING, to).unwrap();
                    assert_eq!(back.to, Destination::Stage(to));
                }
                let error = rework(mode, stage, RUNNING, Stage::Check).unwrap_err();
                assert!(error.contains("returns to build or define"), "{error}");
            }
        }
    }

    #[test]
    fn rework_is_illegal_outside_check_and_finish() {
        for stage in [Stage::Define, Stage::Build] {
            let error = rework(Mode::Full, stage, RUNNING, Stage::Build).unwrap_err();
            assert!(
                error.contains("Rework starts from check or finish"),
                "{error}"
            );
        }
    }

    #[test]
    fn blocked_and_done_runs_cannot_change_stage() {
        for status in [RunStatus::Blocked, RunStatus::Done] {
            assert!(next(Mode::Full, Stage::Build, status).is_err());
            assert!(rework(Mode::Full, Stage::Check, status, Stage::Build).is_err());
        }
    }
}
