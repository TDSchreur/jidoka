use crate::pr::state::PrStatus;
use crate::routing::ModelRouting;
use crate::usage::{
    collection::Collection,
    pauses::{Pause, PauseKind},
    session_attribution::Mark,
    token_usage::Usage,
};
use findings::{FindingsContext, FindingsUpdate};
pub(crate) use findings::{MAX_ANSWERS_PER_UPDATE, ReviewAnswer};
use model_routing::RoutingUpdate;
use reports::ReportsUpdate;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
pub(crate) use store::RunStore;
pub(crate) use summaries::SummariesUpdate;
use tickets::TicketsUpdate;

mod findings;
mod lifecycle;
mod review_comment;
use lifecycle::FindingClassification;
pub(crate) use lifecycle::{
    AgentLiveness, ClassifiedFinding, LifecycleRequest, LifecycleSource,
    merged_during_rework_reason, merged_head_unfetched_reason, parse_lifecycle,
};
pub(crate) use review_comment::{Comment, CommentLink, ReviewComment};
mod model_routing;
mod reports;
mod stage_exit;
pub(crate) use stage_exit::{
    CiEvidence, Evaluation, Exit, ExitOutcome, GateResult, GateStatus, MAX_GATE_RESULTS,
    ReworkRecord, SkippedReview, StageExit, next_rework,
};
mod store;
pub(crate) use store::{AdvanceMetadata, PrResult};
mod summaries;
mod tickets;

// The commands that move a Run through its Stages, in the order a Run meets them: `begin` creates it with its
// worktree, `next` prints the current Stage's instructions, `gate` records gates and advances, `check` compares
// the record with the repository, `inspect` shows it, `find` names the run that owns a pull request, and `cleanup`
// removes the worktree once it is done. `compat` runs the project's contract-diff command for the compatibility
// Review.
pub(crate) mod begin;
pub(crate) mod check;
pub(crate) mod cleanup;
pub(crate) mod compat;
pub(crate) mod find;
pub(crate) mod gate;
pub(crate) mod inspect;
pub(crate) mod next;

pub(crate) const UPDATE_HELP: &str = concat!(
    "Run update options (the stage never changes here; use `jidoka run advance <id>`, or `--force --reason \"<text>\"` when a gate cannot be met):\n  --activity <text> | --clear-activity\n  --mode <full|balanced|fast|jidoka-full|jidoka-balanced|jidoka-fast>\n  --worktree <absolute-path> | --clear-worktree\n  --branch <name> | --clear-branch\n  --base-commit <sha> | --clear-base-commit\n  --spec <http(s)-url|path> | --clear-spec\n  --pr <http(s)-url> | --clear-pr\n",
    tickets::help!(),
    findings::help!(),
    reports::help!(),
    summaries::help!(),
    "  --session <agent-session-id> (repeat; attributes that session's token usage to this run)\n",
    "  --agent-home <codex|claude|copilot>=<absolute-path> (the agent's home folder, whose session logs are read for this run)\n",
    model_routing::help!(),
    "Omitted fields are preserved; clear flags remove them."
);
/// Highest Rework count to bound stored Rework history.
pub(crate) const MAX_REWORK: u32 = 99;
/// Sessions one update may attribute to a run; a run rarely spans more than a handful of agent sessions.
const MAX_SESSIONS: usize = 20;
/// Sessions kept per run; the oldest are dropped first.
const KEEP_SESSIONS: usize = 100;
/// Marks kept on a run's timeline, so a long run cannot grow its record without bound. Marks past the cap are ignored:
/// the oldest are kept, unlike `MAX_EVENTS`, because the first mark anchors the run's active time (ADR-0044). Later work
/// is then attributed to the last mark, which the usage note reports.
pub(crate) const MAX_MARKS: usize = 1000;
/// Blocked and resumed events kept per run, so a run that blocks over and over cannot grow its record without bound;
/// the oldest are dropped first.
pub(crate) const MAX_EVENTS: usize = 1000;
/// CI outcomes kept per run; a run that fails CI more often than this is long past needing a count.
pub(crate) const MAX_CI_OUTCOMES: usize = 100;
/// Longest title, ticket title, ticket report or run report, in bytes: enough for a sentence or two that still fits
/// a dashboard card.
pub(crate) const MAX_TEXT_BYTES: usize = 500;
/// Longest path, URL or reference, in bytes; the common 4096-byte `PATH_MAX`, which no real path exceeds.
const MAX_PATH_BYTES: usize = 4096;
/// Longest activity, blocking reason or stage summary, in bytes: a short paragraph.
pub(crate) const MAX_NOTE_BYTES: usize = 2000;
/// Longest git branch name, in bytes; git itself limits a ref name component to 255 bytes on common file systems.
const MAX_BRANCH_BYTES: usize = 255;
/// Shortest and longest agent session id, in characters: a UUID is 36, and 8 rules out accidental short values.
const SESSION_ID_LENGTH: std::ops::RangeInclusive<usize> = 8..=100;
/// Shortest and longest base commit a run update accepts, in hex digits.
/// 7 is git's default abbreviation and 64 a full SHA-256 id. Stricter than `run::check`'s `ACCEPTED_COMMIT_ID_LENGTH`,
/// which must also read older records.
const BASE_COMMIT_LENGTH: std::ops::RangeInclusive<usize> = 7..=64;
/// Ticket reports or run reports a run may hold in total, so a long run cannot grow its record without bound.
pub(crate) const MAX_REPORTS_PER_RUN: usize = 1000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Run {
    /// In-memory generation of changes that invalidate gate validation.
    #[serde(skip)]
    gate_generation: u64,
    pub(crate) gates: Vec<GateResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) stage_exits: Vec<StageExit>,
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) project: String,
    pub(crate) stage: Stage,
    pub(crate) status: RunStatus,
    #[serde(default)]
    pub(crate) activity: Option<String>,
    /// Why the run is blocked; the dashboard shows it as the status reason.
    #[serde(default)]
    pub(crate) blocking_reason: Option<String>,
    /// Who set the current block, when the run recorded an explicit source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) block_source: Option<LifecycleSource>,
    /// Number of the current or latest Rework: a return from Check or Finish to Build or Define.
    #[serde(default)]
    pub(crate) rework: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) rework_history: Vec<ReworkRecord>,
    #[serde(default)]
    pub(crate) updated_at: Option<u64>,
    /// When the agent last updated the run. Unlike `updated_at`, the dashboard's own pause blocks and
    /// resumes leave it alone, so a pause logged after the agent's last update is never mistaken for
    /// older. Records from before it existed fall back to `updated_at`.
    #[serde(default)]
    pub(crate) agent_updated_at: Option<u64>,
    // Run context. Records from before it existed have none of it: it stays unknown, never guessed.
    /// The canonical repository (main checkout), the same for every linked worktree of it.
    #[serde(default)]
    pub(crate) repository: Option<String>,
    #[serde(default)]
    pub(crate) worktree: Option<String>,
    #[serde(default)]
    pub(crate) branch: Option<String>,
    /// `run cleanup` removed the worktree and branch, so their being unrecorded is not "never recorded".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) workspace_removed: bool,
    #[serde(default)]
    pub(crate) base_commit: Option<String>,
    #[serde(default)]
    pub(crate) mode: Option<Mode>,
    #[serde(default)]
    pub(crate) spec: Option<String>,
    #[serde(default)]
    pub(crate) pr: Option<String>,
    #[serde(default)]
    pub(crate) tickets: Vec<Ticket>,
    /// The attempt assigned when the run explicitly declared that Build has no listed tickets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) unticketed_attempt: Option<u64>,
    /// Last attempt allocated to listed or unticketed work on this run.
    #[serde(default)]
    last_work_attempt: u64,
    #[serde(default)]
    pub(crate) ticket_reports: Vec<TicketReport>,
    #[serde(default)]
    pub(crate) run_reports: Vec<RunReport>,
    /// Issues the checks reported, with their outcomes, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) findings: Vec<Finding>,
    /// One short summary per stage, kept after later stages begin.
    #[serde(default)]
    pub(crate) summaries: BTreeMap<Stage, String>,
    // Token usage. Only identifiers and counts, never log text.
    /// When the stage, rework or active ticket changed, oldest first: how log entries are attributed.
    #[serde(default)]
    pub(crate) timeline: Vec<Mark>,
    /// When the run was blocked and resumed, oldest first. Separate from the timeline, so passes and usage are unaffected.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) events: Vec<RunEvent>,
    /// The CI outcomes `pr wait` and the CI gate saw, oldest first, so `inspect` can tell whether CI repairs ran.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) ci_outcomes: Vec<CiObservation>,
    /// When the run was marked done; usage after that is not the run's.
    #[serde(default)]
    pub(crate) finished_at: Option<u64>,
    /// Evidence or an explicit reason for ending the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) completion: Option<Completion>,
    /// Ids of the agent sessions recorded for this run.
    #[serde(default)]
    pub(crate) sessions: Vec<String>,
    /// The home folder of each agent (`claude`, `codex`, `copilot`) whose session was recorded, as the CLI
    /// resolved it in the agent's environment. Usage collection reads that agent's logs there.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) agent_homes: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) usage: Option<Usage>,
    /// The state of the pull request, read from its host by the dashboard server. Callers cannot set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pr_status: Option<PrStatus>,
    /// The recorded pull request that merged during a Rework without its fixes (ADR-0044). Its merge never
    /// completes the run, and `pr open` opens a follow-up pull request instead of updating it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) merged_during_rework: Option<MergedDuringRework>,
    /// The model-routing selection resolved when the run started; absent when none applied. A selection
    /// recorded in an earlier shape reads as absent.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "routing_or_none"
    )]
    pub(crate) model_routing: Option<ModelRouting>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub(crate) enum Completion {
    Discarded,
    Ci {
        head: String,
        outcome: CiOutcome,
    },
    Merged {
        url: String,
    },
    Override {
        reason: String,
    },
    /// Every gate but the live CI check passed, and the user skipped that one with a reason.
    CiSkipped {
        head: String,
        reason: String,
    },
}

/// A pull request that merged while the run was in a Rework, so the Rework's fixes are not in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct MergedDuringRework {
    pub(crate) url: String,
    /// The Rework the run was in.
    pub(crate) rework: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum CiOutcome {
    Passed,
    NoCi,
}

impl CiOutcome {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Passed => "CI passed",
            Self::NoCi => "No CI",
        }
    }
}

impl Run {
    pub(crate) fn open_findings(&self) -> impl Iterator<Item = &Finding> {
        self.findings
            .iter()
            .filter(|finding| finding.state == FindingState::Open)
    }

    pub(crate) fn active_ticket(&self) -> Option<&Ticket> {
        self.tickets
            .iter()
            .find(|ticket| ticket.status == TicketStatus::InProgress)
    }

    fn allocate_work_attempt(&mut self) -> Result<u64, String> {
        self.last_work_attempt = self
            .last_work_attempt
            .checked_add(1)
            .ok_or("This run has exhausted its work attempts")?;
        Ok(self.last_work_attempt)
    }

    /// The worktree's current HEAD commit.
    ///
    /// # Errors
    ///
    /// Returns a message when the run has no worktree or git cannot read its HEAD.
    pub(crate) fn worktree_head(&self, git: &dyn crate::git::Git) -> Result<String, String> {
        let path = self
            .worktree
            .as_ref()
            .ok_or("Record the run's worktree first")?;
        git.git(Path::new(path), &["rev-parse", "HEAD"])
            .map(|s| s.trim().to_owned())
            .map_err(|e| format!("Could not read the worktree HEAD: {e}"))
    }

    pub(crate) fn check_finish_summary(&self) -> Result<(), String> {
        summaries::check_done(self)
    }

    /// Whether the pull request at `url` merged during a Rework without its fixes (ADR-0044).
    ///
    /// Such a merge never completes the run. Two spellings of one pull request compare equal.
    pub(crate) fn merged_early(&self, url: &str) -> bool {
        self.merged_during_rework.as_ref().is_some_and(|merged| {
            find::pull_request_key(&merged.url) == find::pull_request_key(url)
        })
    }

    /// The early merge of the recorded pull request, when the run still records the one that merged during a Rework.
    pub(crate) fn recorded_pr_merged_early(&self) -> Option<&MergedDuringRework> {
        let url = self.pr.as_deref()?;
        self.merged_during_rework
            .as_ref()
            .filter(|_| self.merged_early(url))
    }

    /// The spans a Rework from done left out of the run's time: from when the run was done to that Rework.
    fn done_spans(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.rework_history
            .iter()
            .filter_map(|rework| Some((rework.done_at?, rework.at)))
    }

    /// Whether the run was active at `ts`, the only time token usage, pauses, idle gaps and attention count.
    ///
    /// A run is active from its first Timeline mark to `finished_at`, except while it was done before a Rework took
    /// it back up (ADR-0044).
    pub(crate) fn active_at(&self, ts: u64) -> bool {
        self.timeline.first().is_some_and(|first| first.at <= ts)
            && self.finished_at.is_none_or(|end| ts <= end)
            && !self.done_spans().any(|(done, back)| done < ts && ts < back)
    }

    /// When each stretch of the run's active time starts: its first Timeline mark, then each Rework from done.
    pub(crate) fn active_starts(&self) -> impl Iterator<Item = u64> + '_ {
        self.timeline
            .first()
            .map(|first| first.at)
            .into_iter()
            .chain(self.done_spans().map(|(_, back)| back))
    }

    /// Whether the run was done for a while between `from` and `to`, so that stretch was not all active time.
    pub(crate) fn done_between(&self, from: u64, to: u64) -> bool {
        self.done_spans()
            .any(|(done, back)| from <= done && back <= to)
    }
}

/// Reads a stored selection, treating only the earlier shape (an object with `roles` or `tasks`) as absent.
/// Any other invalid value is an error.
fn routing_or_none<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<ModelRouting>, D::Error> {
    let Some(value) = Option::<serde_json::Value>::deserialize(deserializer)? else {
        return Ok(None);
    };
    if value
        .as_object()
        .is_some_and(|object| object.contains_key("roles") || object.contains_key("tasks"))
    {
        return Ok(None);
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(serde::de::Error::custom)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Stage {
    Define,
    Build,
    Check,
    Finish,
}

impl Stage {
    pub(crate) const ALL: [Stage; 4] = [Stage::Define, Stage::Build, Stage::Check, Stage::Finish];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Define => "define",
            Self::Build => "build",
            Self::Check => "check",
            Self::Finish => "finish",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RunStatus {
    Running,
    Blocked,
    Done,
}

/// The workflow skill carrying the run.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Mode {
    #[serde(rename = "jidoka-full", alias = "full")]
    Full,
    #[serde(rename = "jidoka-balanced", alias = "balanced")]
    Balanced,
    #[serde(rename = "jidoka-fast", alias = "fast")]
    Fast,
}

impl Mode {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Full => "jidoka-full",
            Self::Balanced => "jidoka-balanced",
            Self::Fast => "jidoka-fast",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum TicketStatus {
    Pending,
    InProgress,
    Done,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(crate) struct Ticket {
    pub(crate) reference: String,
    pub(crate) title: String,
    pub(crate) status: TicketStatus,
    #[serde(default)]
    pub(crate) work_attempt: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ReportKind {
    Skill,
    Activity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RunEventKind {
    Blocked,
    Resumed,
}

/// A moment the run became blocked or resumed, with the stage it was in and, when blocked, why.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct RunEvent {
    pub(crate) at: u64,
    pub(crate) kind: RunEventKind,
    pub(crate) stage: Stage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) source: Option<LifecycleSource>,
}

/// A CI outcome seen on one head commit, with the stage the run was in and when.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct CiObservation {
    pub(crate) at: u64,
    pub(crate) stage: Stage,
    pub(crate) head: String,
    pub(crate) outcome: crate::pr::wait::Outcome,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct RunReport {
    pub(crate) kind: ReportKind,
    pub(crate) text: String,
    pub(crate) stage: Stage,
    pub(crate) at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct TicketReport {
    pub(crate) ticket: String,
    pub(crate) kind: ReportKind,
    pub(crate) text: String,
    pub(crate) stage: Stage,
    pub(crate) at: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum FindingState {
    Open,
    Fixed,
    Dismissed,
    Deferred,
}

/// One issue a check reported, recorded with its outcome.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Finding {
    /// `F1`, `F2`, ... per run.
    pub(crate) id: String,
    pub(crate) check: String,
    pub(crate) location: Option<String>,
    pub(crate) text: String,
    /// The worktree HEAD when the finding was recorded.
    pub(crate) reviewed_commit: String,
    /// The Rework this finding sent the run back to, if it did.
    pub(crate) rework: Option<u32>,
    pub(crate) state: FindingState,
    /// Why it was dismissed or deferred.
    pub(crate) reason: Option<String>,
    /// The worktree HEAD when it was marked fixed.
    pub(crate) fix_commit: Option<String>,
    pub(crate) at: u64,
    /// When its state was last set to something other than open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) resolved_at: Option<u64>,
    /// The pull request comment a `review` Finding came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) review_comment: Option<ReviewComment>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct NewRun {
    pub(crate) title: String,
    pub(crate) project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) repository: Option<String>,
    /// The agent session the run is started from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) session: Option<String>,
    /// The home folder of the agent the session belongs to, keyed by agent.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) agent_homes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) model_routing: Option<ModelRouting>,
}

impl NewRun {
    fn validate(&self) -> io::Result<()> {
        if self.title.trim().is_empty()
            || self.title.len() > MAX_TEXT_BYTES
            || self.title.chars().any(char::is_control)
        {
            return Err(io_invalid(format!(
                "Title must be nonempty, at most {MAX_TEXT_BYTES} bytes, and contain no control characters"
            )));
        }
        if self.project.trim().is_empty()
            || self.project.len() > MAX_PATH_BYTES
            || self.project.chars().any(char::is_control)
        {
            return Err(io_invalid(format!(
                "Project must be nonempty, at most {MAX_PATH_BYTES} bytes, and contain no control characters"
            )));
        }
        if let Some(session) = &self.session {
            check_session_id(session).map_err(io_invalid)?;
        }
        validate_agent_homes(&self.agent_homes).map_err(io_invalid)?;
        if let Some(routing) = &self.model_routing {
            routing.validate().map_err(io_invalid)?;
        }
        if self.repository.as_deref().is_some_and(|repository| {
            repository.len() > MAX_PATH_BYTES
                || repository.chars().any(char::is_control)
                || !is_absolute_path(repository)
        }) {
            return Err(io_invalid(format!(
                "Repository must be an absolute path of at most {MAX_PATH_BYTES} bytes without control characters"
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateRun {
    #[serde(default, skip_serializing_if = "FieldUpdate::is_keep")]
    pub(crate) activity: FieldUpdate,
    #[serde(default, skip_serializing_if = "FieldUpdate::is_keep")]
    pub(crate) mode: FieldUpdate<Mode>,
    #[serde(default, skip_serializing_if = "FieldUpdate::is_keep")]
    pub(crate) worktree: FieldUpdate,
    #[serde(default, skip_serializing_if = "FieldUpdate::is_keep")]
    pub(crate) branch: FieldUpdate,
    #[serde(default, skip_serializing_if = "FieldUpdate::is_keep")]
    pub(crate) base_commit: FieldUpdate,
    #[serde(default, skip_serializing_if = "FieldUpdate::is_keep")]
    pub(crate) spec: FieldUpdate,
    #[serde(default, skip_serializing_if = "FieldUpdate::is_keep")]
    pub(crate) pr: FieldUpdate,
    #[serde(flatten)]
    pub(crate) tickets: TicketsUpdate,
    #[serde(flatten)]
    pub(crate) reports: ReportsUpdate,
    #[serde(flatten)]
    pub(crate) findings: FindingsUpdate,
    #[serde(flatten)]
    pub(crate) summaries: SummariesUpdate,
    /// Agent sessions to attribute to this run, added to the ones already recorded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) sessions: Vec<String>,
    /// Agent home folders keyed by agent; each replaces the one recorded for that agent.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) agent_homes: BTreeMap<String, String>,
    #[serde(flatten)]
    pub(crate) routing: RoutingUpdate,
}

// Missing fields preserve stored values; null clears them; values replace them.
#[derive(Debug, Default, Serialize)]
#[serde(untagged)]
pub(crate) enum FieldUpdate<T = String> {
    #[default]
    Keep,
    Clear,
    Set(T),
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for FieldUpdate<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Option::<T>::deserialize(deserializer)? {
            Some(value) => Self::Set(value),
            None => Self::Clear,
        })
    }
}

impl<T> FieldUpdate<T> {
    pub(crate) fn is_keep(&self) -> bool {
        matches!(self, Self::Keep)
    }

    pub(crate) fn apply(self, target: &mut Option<T>) {
        match self {
            Self::Keep => {}
            Self::Clear => *target = None,
            Self::Set(value) => *target = Some(value),
        }
    }
}

impl FieldUpdate {
    pub(crate) fn validate(&self, limit: usize) -> Result<(), String> {
        if let Self::Set(value) = self
            && (value.trim().is_empty() || value.len() > limit)
        {
            return Err("Run metadata must be nonblank and within its size limit".into());
        }
        Ok(())
    }
}

fn has_control(value: &str) -> bool {
    value.chars().any(char::is_control)
}

/// A URL that is stored and shown as a reference also may not carry a query string or fragment,
/// which is where tokens usually hide.
fn check_plain_url(name: &str, value: &str) -> Result<(), String> {
    check_http_url_with(name, value, false)
}

fn check_http_url_with(name: &str, value: &str, allow_query: bool) -> Result<(), String> {
    if !allow_query && (value.contains('?') || value.contains('#')) {
        return Err(format!(
            "{name} must not contain a query string or fragment, which can carry secrets"
        ));
    }
    if value != value.trim() || value.chars().any(char::is_whitespace) {
        return Err(format!("{name} must not contain spaces"));
    }
    let uri = rocket::http::uri::Absolute::parse(value).ok();
    let valid = uri.as_ref().is_some_and(|uri| {
        (uri.scheme().eq_ignore_ascii_case("http") || uri.scheme().eq_ignore_ascii_case("https"))
            && uri
                .authority()
                .is_some_and(|authority| !authority.host().is_empty())
    });
    if !valid {
        return Err(format!("{name} must be an absolute HTTP(S) URL"));
    }
    if uri
        .and_then(|uri| uri.authority().and_then(|a| a.user_info().map(|_| ())))
        .is_some()
    {
        return Err(format!("{name} must not contain credentials"));
    }
    Ok(())
}

/// Whether `value` starts like a URL scheme (`javascript:`), not a Windows drive (`C:\`).
fn has_scheme(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once(':') else {
        return false;
    };
    let is_scheme = scheme.len() > 1
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
    is_scheme && !rest.is_empty()
}

/// A reference to a document: an `http(s)` URL, or a local path or identifier without a scheme.
pub(crate) fn check_reference(name: &str, value: &str, limit: usize) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > limit {
        return Err(format!("{name} must be nonblank and at most {limit} bytes"));
    }
    if has_control(value) {
        return Err(format!("{name} must not contain control characters"));
    }
    // Leading spaces would hide a URL's scheme from this check yet not from a browser.
    if value != value.trim() {
        return Err(format!("{name} must not start or end with spaces"));
    }
    if value.to_ascii_lowercase().starts_with("http://")
        || value.to_ascii_lowercase().starts_with("https://")
    {
        return check_plain_url(name, value);
    }
    if has_scheme(value) {
        return Err(format!("{name} must be an HTTP(S) URL or a local path"));
    }
    Ok(())
}

/// A run's or group's spec: a reference that may also be a link to one issue or work item comment.
///
/// # Errors
///
/// Returns the reason when the spec is blank, longer than `limit` bytes or not an accepted reference.
pub(crate) fn check_spec(value: &str, limit: usize) -> Result<(), String> {
    if value.len() > limit {
        return Err(format!("Spec must be nonblank and at most {limit} bytes"));
    }
    if let Some(issue) = commented_issue(value) {
        return check_reference("Spec", issue, limit);
    }
    check_reference("Spec", value, limit).map_err(|error| {
        let lower = value.to_ascii_lowercase();
        let is_url = lower.starts_with("http://") || lower.starts_with("https://");
        if is_url && value.contains(['?', '#']) {
            format!(
                "{error}; the only fragments accepted are <issue URL>#issuecomment-<number> and <work item URL>#<number>"
            )
        } else {
            error
        }
    })
}

/// The issue or work item URL of a comment link, `None` for any other value.
///
/// Only a comment number is accepted as the fragment, because a number cannot carry a secret.
fn commented_issue(value: &str) -> Option<&str> {
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let (url, fragment) = value.split_once('#')?;
    if url.contains('?') {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    // The host is not part of the path, so a host named "issues" does not count.
    let (_, path) = rest.split_once('/')?;
    let accepted = if let Some(comment) = fragment.strip_prefix("issuecomment-") {
        let mut segments = path.rsplit('/');
        is_number(comment)
            && segments.next().is_some_and(is_number)
            && segments.next() == Some("issues")
    } else {
        let mut segments = path.strip_suffix('/').unwrap_or(path).rsplit('/');
        is_number(fragment)
            && segments.next().is_some_and(is_number)
            && segments.next() == Some("edit")
            && segments.next() == Some("_workitems")
    };
    accepted.then_some(url)
}

pub(crate) fn check_text(name: &str, value: &str, limit: usize) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > limit {
        return Err(format!("{name} must be nonblank and at most {limit} bytes"));
    }
    if value
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(format!("{name} must not contain control characters"));
    }
    Ok(())
}

/// Whether `value` is written as an absolute path: `/dir`, `\\server\share` or `C:\dir`. The same
/// answer on every system, because a record may be written on one and read on another.
pub(crate) fn is_absolute_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    let windows_drive = bytes.len() > 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    value.starts_with('/') || value.starts_with("\\\\") || windows_drive
}

/// An agent session id such as a UUID: letters, digits, `-`, `_` and `.`, so it is safe to store.
pub(crate) fn check_session_id(id: &str) -> Result<(), String> {
    let valid = SESSION_ID_LENGTH.contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if valid {
        Ok(())
    } else {
        Err(format!(
            "A session id must be {} to {} letters, digits, \"-\", \"_\" or \".\"",
            SESSION_ID_LENGTH.start(),
            SESSION_ID_LENGTH.end()
        ))
    }
}

fn io_invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

impl UpdateRun {
    /// Whether the update only records `review` Findings. Pull request review is often handed to the run from
    /// outside it, by a pull request watch, so such an update is not the run's agent at work (#739). A `user`
    /// Finding comes from the run's own coordinator and counts as agent activity. The caller's session and agent
    /// home do not matter: the CLI appends them to every update, and a review-only update comes from an
    /// observer, not the run's agent (#753).
    pub(crate) fn only_review_findings(&self) -> bool {
        // Destructured so that a new field must be considered here.
        let Self {
            activity,
            mode,
            worktree,
            branch,
            base_commit,
            spec,
            pr,
            tickets,
            reports,
            findings,
            summaries,
            sessions: _,
            agent_homes: _,
            routing,
        } = self;
        findings.only_review()
            && [activity, worktree, branch, base_commit, spec, pr]
                .iter()
                .all(|field| field.is_keep())
            && mode.is_keep()
            && tickets.is_empty()
            && reports.is_empty()
            && summaries.is_empty()
            && routing.model_routing.is_keep()
    }

    /// Whether the update only records what a delegated worker records: Findings marked `fixed`, ticket
    /// statuses, reports and the activity note. A subagent that does only this is not the run's coordinator
    /// (#776); any other field is the owner's.
    pub(crate) fn only_worker_progress(&self) -> bool {
        // Destructured so that a new field must be considered here.
        let Self {
            activity: _,
            mode,
            worktree,
            branch,
            base_commit,
            spec,
            pr,
            tickets,
            reports: _,
            findings,
            summaries,
            sessions: _,
            agent_homes: _,
            routing,
        } = self;
        findings.only_fixed()
            && [worktree, branch, base_commit, spec, pr]
                .iter()
                .all(|field| field.is_keep())
            && mode.is_keep()
            && tickets.only_statuses()
            && summaries.is_empty()
            && routing.model_routing.is_keep()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        self.activity.validate(MAX_NOTE_BYTES)?;
        if matches!(self.mode, FieldUpdate::Clear) {
            return Err("The workflow mode cannot be cleared".into());
        }
        if let FieldUpdate::Set(value) = &self.worktree {
            check_text("Worktree", value, MAX_PATH_BYTES)?;
            if has_control(value) || !is_absolute_path(value) {
                return Err("Worktree must be an absolute path without control characters".into());
            }
        }
        if let FieldUpdate::Set(value) = &self.branch
            && (value.is_empty()
                || value.len() > MAX_BRANCH_BYTES
                || value.starts_with(['-', '/'])
                || value.ends_with(['/', '.'])
                || value.ends_with(".lock")
                || value.contains("..")
                || value.contains("@{")
                || value.contains("//")
                || value
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c)))
        {
            return Err("Branch must be a valid git branch name: no spaces, control characters or any of ~ ^ : ? * [ \\ \"..\" \"@{\", and not starting with \"-\"".into());
        }
        if let FieldUpdate::Set(value) = &self.base_commit
            && (!BASE_COMMIT_LENGTH.contains(&value.len())
                || !value.chars().all(|c| c.is_ascii_hexdigit()))
        {
            return Err(format!(
                "Base commit must be {} to {} hexadecimal characters",
                BASE_COMMIT_LENGTH.start(),
                BASE_COMMIT_LENGTH.end()
            ));
        }
        if let FieldUpdate::Set(value) = &self.spec {
            check_spec(value, MAX_PATH_BYTES)?;
        }
        if let FieldUpdate::Set(value) = &self.pr {
            check_plain_url("Pull request", value)?;
        }
        self.tickets.validate()?;
        self.reports.validate()?;
        self.findings.validate()?;
        self.summaries.validate()?;
        validate_sessions(&self.sessions)?;
        validate_agent_homes(&self.agent_homes)
    }
}

/// Agent homes keyed by a known agent, each an absolute path on this system of at most `MAX_PATH_BYTES`
/// without control characters. The dashboard reads logs there, so nothing else is accepted.
pub(crate) fn validate_agent_homes(homes: &BTreeMap<String, String>) -> Result<(), String> {
    for (agent, home) in homes {
        if crate::agent::Agent::parse(agent).is_none() {
            return Err(format!(
                "Unknown agent for an agent home: {agent:?}; use {}",
                crate::agent::Agent::list()
            ));
        }
        if !is_valid_agent_home(home) {
            return Err(format!(
                "The {agent} agent home must be an absolute path of at most {MAX_PATH_BYTES} bytes without control characters"
            ));
        }
    }
    Ok(())
}

/// Whether `home` can be recorded as an agent home: an absolute path on this system of at most
/// `MAX_PATH_BYTES` without control characters.
pub(crate) fn is_valid_agent_home(home: &str) -> bool {
    home.len() <= MAX_PATH_BYTES && !has_control(home) && Path::new(home).is_absolute()
}

pub(crate) fn validate_sessions(sessions: &[String]) -> Result<(), String> {
    for session in sessions {
        check_session_id(session)?;
    }
    if sessions.len() > MAX_SESSIONS {
        return Err(format!(
            "At most {MAX_SESSIONS} sessions can be given at once"
        ));
    }
    Ok(())
}

impl Run {
    pub(crate) fn record_sessions(&mut self, sessions: Vec<String>) {
        for session in sessions {
            if !self.sessions.contains(&session) {
                self.sessions.push(session);
            }
        }
        if self.sessions.len() > KEEP_SESSIONS {
            self.sessions.drain(..self.sessions.len() - KEEP_SESSIONS);
        }
    }

    /// Records agent homes; the latest home of an agent replaces the one recorded before.
    pub(crate) fn record_agent_homes(&mut self, homes: BTreeMap<String, String>) {
        self.agent_homes.extend(homes);
    }
}

/// Parses `name=value` where the name may not contain `=`.
fn split_pair<'a>(flag: &str, value: &'a str) -> Result<(&'a str, &'a str), String> {
    value
        .split_once('=')
        .ok_or_else(|| format!("{flag} needs the form <name>=<value>, got {value:?}"))
}

fn repeated(flag: &str) -> String {
    format!("Repeated or conflicting run update option: {flag}")
}

pub(crate) fn parse_update(options: &[&str]) -> Result<UpdateRun, String> {
    let mut update = UpdateRun::default();
    let mut args = options.iter();
    let mut last_flag = None;
    while let Some(flag) = args.next() {
        let previous = last_flag.replace(*flag);
        let mut next_value = || {
            let value = args
                .next()
                .ok_or_else(|| format!("Missing value for {flag}\n{UPDATE_HELP}"))?;
            // A lone `--word` is most likely the next option after a forgotten value.
            // Free text such as "--rework is odd" has whitespace and passes.
            if value.starts_with("--") && !value.contains(char::is_whitespace) {
                return Err(format!(
                    "Missing value for {flag}: found {value}, which looks like an option\n{UPDATE_HELP}"
                ));
            }
            Ok(value)
        };
        match *flag {
            "--mode" => {
                if !update.mode.is_keep() {
                    return Err(repeated(flag));
                }
                let mode = next_value()?;
                update.mode = FieldUpdate::Set(serde_json::from_value(serde_json::Value::from(*mode)).map_err(|_| {
                    format!("Invalid value for --mode: {mode}; use full, balanced or fast (also accepted: jidoka-full, jidoka-balanced, jidoka-fast)")
                })?);
                continue;
            }
            "--ticket" | "--clear-tickets" | "--unticketed" | "--ticket-status" => {
                update.tickets.parse_option(flag, &mut next_value)?;
                continue;
            }
            "--model-routing" | "--clear-model-routing" => {
                update.routing.parse_option(flag, &mut next_value)?;
                continue;
            }
            "--run-report" | "--ticket-report" => {
                update.reports.parse_option(flag, &mut next_value)?;
                continue;
            }
            "--summary" | "--clear-summary" => {
                update.summaries.parse_option(flag, &mut next_value)?;
                continue;
            }
            "--session" => {
                let id = next_value()?;
                check_session_id(id)?;
                if !update.sessions.iter().any(|known| known == *id) {
                    update.sessions.push((*id).to_string());
                }
                continue;
            }
            "--agent-home" => {
                let (agent, home) = split_pair(flag, next_value()?)?;
                update
                    .agent_homes
                    .insert(agent.to_string(), home.to_string());
                continue;
            }
            "--finding" | "--finding-status" => {
                update.findings.parse_option(flag, &mut next_value)?;
                continue;
            }
            "--review-comment" => {
                let link = next_value()?;
                update.findings.parse_review_comment(previous, link)?;
                continue;
            }
            _ => {}
        }
        let field = match *flag {
            "--activity" | "--clear-activity" => &mut update.activity,
            "--worktree" | "--clear-worktree" => &mut update.worktree,
            "--branch" | "--clear-branch" => &mut update.branch,
            "--base-commit" | "--clear-base-commit" => &mut update.base_commit,
            "--spec" | "--clear-spec" => &mut update.spec,
            "--pr" | "--clear-pr" => &mut update.pr,
            _ => return Err(format!("Unknown run update option: {flag}\n{UPDATE_HELP}")),
        };
        if !field.is_keep() {
            return Err(repeated(flag));
        }
        *field = if flag.starts_with("--clear-") {
            FieldUpdate::Clear
        } else {
            FieldUpdate::Set((*next_value()?).to_string())
        };
    }
    update.validate()?;
    Ok(update)
}

pub(crate) fn updated_now() -> io::Result<u64> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis();
    u64::try_from(millis).map_err(io::Error::other)
}

impl FieldUpdate {
    /// Commit ids are stored in lowercase, whichever case they were given in.
    fn map_hex(self) -> Self {
        match self {
            Self::Set(value) => Self::Set(value.to_ascii_lowercase()),
            other => other,
        }
    }
}

/// Appends a mark when the stage, rework or ticket in progress differs from the last one. The mark keeps
/// the activity given with the update that created it.
fn mark(run: &mut Run, at: u64, activity: Option<String>) {
    let stage = run.stage;
    let building = matches!(stage, Stage::Build);
    let current = Mark {
        at,
        stage,
        // A run is back in Define only through a Rework to Define, so its Define mark carries that Rework.
        rework: if building || stage == Stage::Define {
            run.rework
        } else {
            None
        },
        ticket: if building {
            run.active_ticket().map(|ticket| ticket.reference.clone())
        } else {
            None
        },
        activity,
    };
    let changed = run.timeline.last().is_none_or(|last| {
        (last.stage, last.rework, &last.ticket) != (current.stage, current.rework, &current.ticket)
    });
    if changed && run.timeline.len() < MAX_MARKS {
        run.timeline.push(current);
    }
}

/// A new record id: the current time in nanoseconds, moved up while `taken` says it is in use.
pub(crate) fn new_id(taken: impl Fn(&str) -> bool) -> io::Result<String> {
    let mut id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    while taken(&id.to_string()) {
        id += 1;
    }
    Ok(id.to_string())
}

pub(crate) fn lock_error<T>(_: std::sync::PoisonError<T>) -> io::Error {
    io::Error::other("run storage lock was poisoned")
}

pub(crate) fn load_runs(path: &Path) -> io::Result<Vec<Run>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

pub(crate) fn save_records<T: Serialize>(path: &Path, records: &[T]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("run storage has no parent directory"))?;
    fs::create_dir_all(parent)?;
    let temp = path.with_extension("json.tmp");
    {
        use std::io::Write;
        // Flushed to disk before the rename, so a crash leaves the old or the new file, never a torn one.
        let mut file = fs::File::create(&temp)?;
        file.write_all(&serde_json::to_vec(records)?)?;
        file.sync_all()?;
    }
    fs::rename(temp, path)
}

#[cfg(test)]
pub(crate) mod tests;
