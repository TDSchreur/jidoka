//! Intentional status changes: blocking and resuming a run, and the lifecycle requests.

use super::{
    MAX_EVENTS, MAX_NOTE_BYTES, PauseKind, Run, RunEvent, RunEventKind, RunStatus, Stage,
    UpdateRun, check_text,
};
use crate::usage::{collection::within_watch_window, token_usage::UsageStatus};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum LifecycleSource {
    Agent,
    Pause,
    PullRequest,
    Workspace,
}

/// Whether an agent is working on a run, as `run find` and `run inspect` report it (ADR-0045).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum AgentLiveness {
    /// Running, and the dashboard reads its agent's session logs, so a stop would have blocked it.
    Active,
    /// Blocked: by the dashboard when the agent's session stopped, otherwise waiting for the user.
    Stopped,
    /// Running, but the dashboard cannot confirm that it would notice the agent stopping.
    Unknown,
    /// Done: no agent works on a done run.
    None,
}

impl AgentLiveness {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Stopped => "stopped",
            Self::Unknown => "unknown",
            Self::None => "none",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum FindingClassification {
    Wording,
    Behavior,
}

impl FindingClassification {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Wording => "wording",
            Self::Behavior => "behavior",
        }
    }
}

/// The Coordinator's classification of the proposed fix for one Finding.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClassifiedFinding {
    pub(crate) id: String,
    pub(crate) classification: FindingClassification,
}

pub(super) const DISCARDED_WORKSPACE: &str = "Discarded worktree and branch";
/// The activity a merged `run cleanup` records, worded like `DISCARDED_WORKSPACE` so both cleanups read alike.
pub(super) const CLEANED_UP_WORKSPACE: &str = "Cleaned up worktree and branch";

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum LifecycleRequest {
    Block {
        reason: String,
    },
    Resume {
        source: String,
    },
    Rework {
        findings: Vec<ClassifiedFinding>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        decision: Option<String>,
        /// Build, or Define to change the spec first.
        #[serde(default = "rework_destination")]
        to: Stage,
    },
    WorkspaceBlocked {
        reason: String,
    },
    WorkspaceCleanedUp {
        worktree: Option<String>,
        branch: Option<String>,
    },
    WorkspaceDiscarded {
        worktree: Option<String>,
        branch: Option<String>,
    },
    WorkspaceReady {
        update: Box<UpdateRun>,
    },
}

/// Why a run is blocked when its pull request merged during Rework `rework`.
pub(crate) fn merged_during_rework_reason(rework: u32) -> String {
    format!(
        "Pull request merged during Rework {rework}; its fixes are not in it. Choose a follow-up pull request or discard the run."
    )
}

/// Why a run is blocked when its pull request merged after Rework `rework` at a head `commit` it could not fetch.
pub(crate) fn merged_head_unfetched_reason(rework: u32, commit: &str) -> String {
    format!(
        "Pull request merged after Rework {rework}, but its merged head {commit} could not be fetched from origin, so it is unknown whether the fixes are in it. Check that commit, then choose a follow-up pull request or discard the run."
    )
}

fn rework_destination() -> Stage {
    Stage::Build
}

impl Run {
    pub(crate) fn block(
        &mut self,
        reason: &str,
        source: LifecycleSource,
        at: u64,
    ) -> Result<(), String> {
        if self.status != RunStatus::Running {
            return Err("Only a running run can be blocked".into());
        }
        self.set_block(reason, source, at)
    }

    /// Blocks a run whose pull request at `url` merged during Rework `rework`, and records that merge (ADR-0044).
    ///
    /// The merge lacks, or may lack, the Rework's fixes, as `reason` says. It replaces an earlier block's reason; the
    /// user chooses between a follow-up pull request and discarding the run.
    ///
    /// # Errors
    ///
    /// Returns a message when the run is done, so it cannot be blocked.
    pub(crate) fn block_merged_during_rework(
        &mut self,
        url: &str,
        rework: u32,
        reason: &str,
        at: u64,
    ) -> Result<(), String> {
        if !matches!(self.status, RunStatus::Running | RunStatus::Blocked) {
            return Err("Only a running or blocked run can be blocked".into());
        }
        self.set_block(reason, LifecycleSource::PullRequest, at)?;
        self.merged_during_rework = Some(super::MergedDuringRework {
            url: url.to_owned(),
            rework,
        });
        self.activity = None;
        Ok(())
    }

    pub(crate) fn resume(
        &mut self,
        reason: &str,
        source: LifecycleSource,
        at: u64,
    ) -> Result<(), String> {
        if self.status != RunStatus::Blocked {
            return Err("Only a blocked run can be resumed".into());
        }
        check_text("Resume source", reason, MAX_NOTE_BYTES)?;
        self.status = RunStatus::Running;
        self.blocking_reason = None;
        self.block_source = None;
        self.lifecycle_event(RunEventKind::Resumed, reason, source, at);
        Ok(())
    }

    /// Whether a blocked run may require a person's attention.
    pub(crate) fn needs_you(&self) -> bool {
        self.status == RunStatus::Blocked && self.pause() != Some(PauseKind::Compaction)
    }

    /// The pause the dashboard blocked this run for: `None` for a run that is not blocked, and for a block
    /// the agent or a person set, even when its reason reads like a pause's.
    pub(crate) fn pause(&self) -> Option<PauseKind> {
        if !self.automatically_blocked() {
            return None;
        }
        self.blocking_reason
            .as_deref()
            .and_then(PauseKind::from_reason)
    }

    /// Whether an agent is working on this run. `usage_collection` says whether the dashboard collects
    /// usage; `now` is milliseconds since the Unix epoch.
    ///
    /// A running run is `Active` only when the dashboard would block it once its agent stops: usage
    /// collection is on, the run's usage was read from its session logs, and the dashboard still watches
    /// it for pauses. Anything it cannot confirm is `Unknown`, never `Active`.
    pub(crate) fn agent_liveness(&self, usage_collection: bool, now: u64) -> AgentLiveness {
        match self.status {
            RunStatus::Done => AgentLiveness::None,
            RunStatus::Blocked => AgentLiveness::Stopped,
            RunStatus::Running => {
                let tracked = self
                    .usage
                    .as_ref()
                    .is_some_and(|usage| usage.status != UsageStatus::NotTracked);
                if usage_collection && tracked && within_watch_window(self, now) {
                    AgentLiveness::Active
                } else {
                    AgentLiveness::Unknown
                }
            }
        }
    }

    pub(crate) fn automatically_blocked(&self) -> bool {
        self.status == RunStatus::Blocked
            && match self.block_source {
                Some(source) => source == LifecycleSource::Pause,
                None => self
                    .blocking_reason
                    .as_deref()
                    .is_some_and(|reason| PauseKind::from_reason(reason).is_some()),
            }
    }

    pub(super) fn refresh_block(
        &mut self,
        reason: &str,
        source: LifecycleSource,
        at: u64,
    ) -> Result<(), String> {
        // Only the automation that owns a block may refresh its reason.
        if (source == LifecycleSource::Pause && self.automatically_blocked())
            || (self.status == RunStatus::Blocked && self.block_source == Some(source))
        {
            self.set_block(reason, source, at)?;
        }
        Ok(())
    }

    fn set_block(&mut self, reason: &str, source: LifecycleSource, at: u64) -> Result<(), String> {
        check_text("Blocking reason", reason, MAX_NOTE_BYTES)?;
        self.status = RunStatus::Blocked;
        self.blocking_reason = Some(reason.to_string());
        self.block_source = Some(source);
        self.lifecycle_event(RunEventKind::Blocked, reason, source, at);
        Ok(())
    }

    fn lifecycle_event(
        &mut self,
        kind: RunEventKind,
        reason: &str,
        source: LifecycleSource,
        at: u64,
    ) {
        self.events.push(RunEvent {
            at,
            kind,
            stage: self.stage,
            reason: Some(reason.to_string()),
            source: Some(source),
        });
        if self.events.len() > MAX_EVENTS {
            self.events.drain(..self.events.len() - MAX_EVENTS);
        }
    }
}

pub(crate) fn parse_lifecycle(action: &str, options: &[&str]) -> Result<LifecycleRequest, String> {
    match (action, options) {
        ("block", ["--reason", reason]) => {
            check_text("Blocking reason", reason, MAX_NOTE_BYTES)?;
            Ok(LifecycleRequest::Block {
                reason: (*reason).into(),
            })
        }
        ("resume", ["--source", source]) => {
            check_text("Resume source", source, MAX_NOTE_BYTES)?;
            Ok(LifecycleRequest::Resume {
                source: (*source).into(),
            })
        }
        ("rework", _) => parse_rework(options),
        ("block", _) => Err("Use jidoka run block <id> --reason <text>".into()),
        ("resume", _) => Err("Use jidoka run resume <id> --source <text>".into()),
        _ => Err(format!("Unknown lifecycle action: {action}")),
    }
}

fn parse_rework(options: &[&str]) -> Result<LifecycleRequest, String> {
    let usage = || {
        "Use jidoka run rework <id> [--to <build|define>] --finding <id>=<wording|behavior> ... [--decision <text>]; include each open Finding once".to_string()
    };
    let mut findings = Vec::new();
    let mut decision = None;
    let mut to = None;
    let (pairs, extra) = options.as_chunks::<2>();
    if !extra.is_empty() {
        return Err(usage());
    }
    for pair in pairs {
        match pair {
            ["--finding", value] => {
                let (id, classification) = value.split_once('=').ok_or_else(usage)?;
                let classification = match classification {
                    "wording" => FindingClassification::Wording,
                    "behavior" => FindingClassification::Behavior,
                    _ => return Err(usage()),
                };
                if id.is_empty() {
                    return Err(usage());
                }
                findings.push(ClassifiedFinding {
                    id: id.to_owned(),
                    classification,
                });
            }
            ["--decision", value] if decision.is_none() => {
                check_text("Rework decision", value, MAX_NOTE_BYTES)?;
                decision = Some((*value).into());
            }
            ["--to", value] if to.is_none() => {
                to = Some(match *value {
                    "build" => Stage::Build,
                    "define" => Stage::Define,
                    _ => return Err(usage()),
                });
            }
            _ => return Err(usage()),
        }
    }
    if findings.is_empty() {
        return Err(usage());
    }
    Ok(LifecycleRequest::Rework {
        findings,
        decision,
        to: to.unwrap_or(Stage::Build),
    })
}

#[cfg(test)]
mod tests {
    use super::{AgentLiveness, parse_lifecycle};
    use crate::run::Run;
    use crate::usage::pauses::PauseKind;

    const NOW: u64 = 1_800_000_000_000;

    /// A run with `status`, updated an hour before `NOW`, and `usage` as stored.
    fn run(status: &str, usage: serde_json::Value) -> Run {
        let mut run = serde_json::json!({
            "id": "1", "title": "t", "project": "/p", "stage": "build", "status": status, "gates": [],
            "updated_at": NOW - 3_600_000
        });
        if !usage.is_null() {
            run["usage"] = usage;
        }
        serde_json::from_value(run).unwrap()
    }

    fn tracked() -> serde_json::Value {
        serde_json::json!({"status": "tracked", "collected_at": NOW})
    }

    #[test]
    fn a_pause_block_reports_its_kind_but_an_agent_block_does_not() {
        let blocked = |reason: &str, source: Option<&str>| {
            let mut run = run("blocked", serde_json::Value::Null);
            run.blocking_reason = Some(reason.into());
            run.block_source = source.map(|s| serde_json::from_value(s.into()).unwrap());
            run
        };
        let compaction = PauseKind::Compaction.reason();
        assert_eq!(
            blocked(compaction, Some("pause")).pause(),
            Some(PauseKind::Compaction)
        );
        // A legacy run without a block source: the reason decides.
        assert_eq!(
            blocked(PauseKind::AgentStopped.reason(), None).pause(),
            Some(PauseKind::AgentStopped)
        );
        assert_eq!(blocked("Needs a decision", None).pause(), None);
        // The agent set this block, so its reason is not a pause.
        assert_eq!(blocked(compaction, Some("agent")).pause(), None);
        assert!(blocked(compaction, Some("agent")).needs_you());
        assert_eq!(run("running", serde_json::Value::Null).pause(), None);
    }

    #[test]
    fn a_done_run_has_no_agent() {
        assert_eq!(
            run("done", tracked()).agent_liveness(true, NOW),
            AgentLiveness::None
        );
    }

    #[test]
    fn a_blocked_run_has_a_stopped_agent() {
        assert_eq!(
            run("blocked", tracked()).agent_liveness(true, NOW),
            AgentLiveness::Stopped
        );
    }

    #[test]
    fn a_running_run_whose_logs_are_read_has_an_active_agent() {
        assert_eq!(
            run("running", tracked()).agent_liveness(true, NOW),
            AgentLiveness::Active
        );
    }

    #[test]
    fn a_running_run_without_tracked_usage_is_unknown() {
        let not_tracked = serde_json::json!({"status": "not-tracked", "reason": "no session", "collected_at": NOW});
        for usage in [serde_json::Value::Null, not_tracked] {
            assert_eq!(
                run("running", usage).agent_liveness(true, NOW),
                AgentLiveness::Unknown
            );
        }
        // Past the watch window the dashboard no longer looks for its pauses.
        let later = NOW + 8 * 24 * 60 * 60 * 1000;
        assert_eq!(
            run("running", tracked()).agent_liveness(true, later),
            AgentLiveness::Unknown
        );
    }

    #[test]
    fn a_running_run_is_unknown_when_usage_collection_is_off() {
        assert_eq!(
            run("running", tracked()).agent_liveness(false, NOW),
            AgentLiveness::Unknown
        );
    }

    #[test]
    fn rework_takes_one_build_or_define_destination() {
        for options in [
            [
                "--to",
                "define",
                "--to",
                "define",
                "--finding",
                "F1=behavior",
            ]
            .as_slice(),
            &["--to", "check", "--finding", "F1=behavior"],
        ] {
            let error = parse_lifecycle("rework", options).unwrap_err();
            assert!(error.contains("[--to <build|define>]"), "{error}");
        }
    }
}
