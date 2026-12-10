//! The Findings part of a `jidoka run update`: new Findings and outcomes for recorded ones.

use super::find::pull_request_key;
use super::review_comment::{CommentLink, ReviewComment};
use super::{Finding, FindingState, MAX_TEXT_BYTES, Run, RunStatus, Stage, check_text};
use serde::{Deserialize, Serialize};

/// The security review runs in Check outside the check catalog, so its Findings name it separately.
const SECURITY_FINDING_CHECK: &str = "security";
/// The check name of a Finding raised by pull request or human review, mostly in Finish.
const REVIEW_FINDING_CHECK: &str = "review";
/// The check name of a Finding the user asked for directly, mostly in Finish.
const USER_FINDING_CHECK: &str = "user";

/// Findings one update may record; matches `MAX_REPORTS_PER_UPDATE`.
const MAX_FINDINGS_PER_UPDATE: usize = 100;
/// Review answers one update may record, as many as Findings, so `pr open` answers at most this many per call.
pub(crate) const MAX_ANSWERS_PER_UPDATE: usize = MAX_FINDINGS_PER_UPDATE;
/// Findings a run may hold in total, so a long run cannot grow its record without bound, like its reports.
const MAX_FINDINGS_PER_RUN: usize = 1000;

/// Help lines for the Findings flags, as a macro so `UPDATE_HELP` can stay a `const` built with `concat!`.
macro_rules! help {
    () => {
        concat!(
            "  --finding <check> <location|-> <text> (repeat; in Check, in Finish, or in Build during a Rework; on a done run only review and user, while it can still start a Rework; records an issue as an open Finding, F1, F2, ...; check review is for pull request or human review and user for a direct request from the user)\n",
            "  --review-comment <link> (right after a --finding of check review: the pull request comment it came from; a comment already recorded on the run is skipped and the Finding that has it named)\n",
            "  --finding-status <id>=<open|fixed|dismissed|deferred>[:<reason>] (repeat; dismissed and deferred need a reason; fixed also in Build during a Rework but never in Finish; open never on a done run)\n"
        )
    };
}
pub(super) use help;

/// The checks a Finding may name: the catalog's checks, the security review, and the review and user sources.
fn finding_checks() -> impl Iterator<Item = &'static str> {
    crate::reviews::CATALOG
        .iter()
        .map(|review| review.name)
        .chain([
            SECURITY_FINDING_CHECK,
            REVIEW_FINDING_CHECK,
            USER_FINDING_CHECK,
        ])
}

/// Why a done run reopens no Finding: a review follow-up is recorded as a new Finding instead.
const DONE_REOPENS_NO_FINDINGS: &str =
    "a done run reopens no Findings; record the follow-up as a new review or user Finding";

/// Refuses Findings in Finish until the run has a mode; every mode has a Rework to fix them (ADR-0053).
fn ensure_finish_takes_findings(run: &Run) -> Result<(), String> {
    match run.mode {
        Some(_) => Ok(()),
        None => Err("Record the run's mode first".into()),
    }
}

/// The Rework an update in `stage` works in when that is Build during a Rework; Findings it records belong to it.
fn build_rework(run: &Run, stage: Stage) -> Option<u32> {
    run.rework.filter(|_| stage == Stage::Build)
}

/// A finding as submitted by an update.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewFinding {
    pub(crate) check: String,
    #[serde(default)]
    pub(crate) location: Option<String>,
    pub(crate) text: String,
    /// The link to the pull request comment a `review` Finding came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) review_comment: Option<String>,
}

/// A new outcome for a recorded finding.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FindingStatus {
    pub(crate) id: String,
    pub(crate) state: FindingState,
    #[serde(default)]
    pub(crate) reason: Option<String>,
}

/// What answering a Finding's review comment came to, as `jidoka pr open` reports it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewAnswer {
    /// The Finding whose review comment was answered.
    pub(crate) id: String,
    /// Whether the reply is posted, also when resolving the comment failed after it.
    #[serde(default)]
    pub(crate) replied: bool,
    /// Why the answer failed; none when the comment was answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
}

/// What an update does to the run's Findings.
#[derive(Debug, Default, Deserialize, Serialize)]
pub(crate) struct FindingsUpdate {
    /// Findings to record; in Check, in Finish, or in Build during a Rework.
    #[serde(rename = "findings", default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) new: Vec<NewFinding>,
    /// Outcomes for recorded findings.
    #[serde(
        rename = "finding_status",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) statuses: Vec<FindingStatus>,
    /// Review comments `jidoka pr open` answered, or failed to answer, after its push.
    #[serde(
        rename = "review_answers",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) answers: Vec<ReviewAnswer>,
}

/// What `apply` needs to know about the update around the Findings.
pub(crate) struct FindingsContext<'a> {
    /// Where the update started.
    pub(crate) stage: Stage,
    /// The update's timestamp, for new and resolved Findings.
    pub(crate) at: u64,
    pub(crate) git: &'a dyn crate::git::Git,
}

impl FindingsUpdate {
    /// Reads `--finding` or `--finding-status` and the values after it.
    pub(super) fn parse_option<'a>(
        &mut self,
        flag: &str,
        next_value: &mut dyn FnMut() -> Result<&'a &'a str, String>,
    ) -> Result<(), String> {
        if flag == "--finding" {
            let check = *next_value()?;
            let location = *next_value()?;
            let text = *next_value()?;
            self.new.push(NewFinding {
                check: check.to_string(),
                location: (location != "-").then(|| location.to_string()),
                text: text.to_string(),
                review_comment: None,
            });
            return Ok(());
        }
        let value = *next_value()?;
        let bad = || {
            format!(
                "--finding-status needs <id>=<open|fixed|dismissed|deferred>[:<reason>], got {value:?}"
            )
        };
        let (id, rest) = value.split_once('=').ok_or_else(bad)?;
        let (state, reason) = match rest.split_once(':') {
            Some((state, reason)) => (state, Some(reason.to_string())),
            None => (rest, None),
        };
        let state = serde_json::from_value(state.into()).map_err(|_| bad())?;
        if self.statuses.iter().any(|known| known.id == id) {
            return Err(format!("Finding status for {id} given twice"));
        }
        self.statuses.push(FindingStatus {
            id: id.to_string(),
            state,
            reason,
        });
        Ok(())
    }

    /// Reads `--review-comment <link>`, which belongs to the `--finding` given right before it (`previous`).
    ///
    /// # Errors
    ///
    /// Returns a message when the option right before it was not a `--finding`.
    pub(super) fn parse_review_comment(
        &mut self,
        previous: Option<&str>,
        link: &str,
    ) -> Result<(), String> {
        let finding = self
            .new
            .last_mut()
            .filter(|_| previous == Some("--finding"))
            .ok_or("--review-comment belongs to the --finding right before it: give it right after that Finding's text")?;
        finding.review_comment = Some(link.to_string());
        Ok(())
    }

    /// Whether the update records only new `review` Findings, with or without their review comments.
    pub(super) fn only_review(&self) -> bool {
        !self.new.is_empty()
            && self.statuses.is_empty()
            && self.answers.is_empty()
            && self
                .new
                .iter()
                .all(|finding| finding.check == REVIEW_FINDING_CHECK)
    }

    /// Whether the update only marks Findings `fixed`, as a delegated fixer does.
    pub(super) fn only_fixed(&self) -> bool {
        self.new.is_empty()
            && self.answers.is_empty()
            && self
                .statuses
                .iter()
                .all(|status| status.state == FindingState::Fixed)
    }

    /// Checks the limits, check names, texts and outcome reasons before anything is applied.
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.new.len() > MAX_FINDINGS_PER_UPDATE {
            return Err(format!(
                "At most {MAX_FINDINGS_PER_UPDATE} findings can be recorded at once"
            ));
        }
        for finding in &self.new {
            if !finding_checks().any(|name| name == finding.check) {
                let names: Vec<_> = finding_checks().collect();
                return Err(format!(
                    "Unknown check {:?} for --finding; use one of: {} (Standards and Spec findings of jidoka-code-review use code-review)",
                    finding.check,
                    names.join(", ")
                ));
            }
            check_text("Finding text", &finding.text, MAX_TEXT_BYTES)?;
            if let Some(location) = &finding.location {
                check_text("Finding location", location, MAX_TEXT_BYTES)?;
            }
            if let Some(link) = &finding.review_comment {
                if finding.check != REVIEW_FINDING_CHECK {
                    return Err(format!(
                        "--review-comment is only for a Finding of check {REVIEW_FINDING_CHECK}, not {:?}",
                        finding.check
                    ));
                }
                check_text("Review comment", link, MAX_TEXT_BYTES)?;
                CommentLink::parse(link)?;
            }
        }
        if self.answers.len() > MAX_ANSWERS_PER_UPDATE {
            return Err(format!(
                "At most {MAX_ANSWERS_PER_UPDATE} review answers can be recorded at once"
            ));
        }
        for answer in &self.answers {
            if let Some(error) = &answer.error {
                check_text("Review answer error", error, MAX_TEXT_BYTES)?;
            }
        }
        for status in &self.statuses {
            match (status.state, status.reason.as_deref()) {
                (FindingState::Dismissed | FindingState::Deferred, reason) => {
                    check_text(
                        &format!("The reason for {} ({:?})", status.id, status.state),
                        reason.unwrap_or(""),
                        MAX_TEXT_BYTES,
                    )?;
                }
                (_, Some(_)) => {
                    return Err(format!(
                        "Finding {} cannot take a reason in state {:?}; only dismissed and deferred do",
                        status.id, status.state
                    ));
                }
                (_, None) => {}
            }
        }
        Ok(())
    }

    /// Refuses outcomes the run's stage and status do not allow, before any is applied.
    fn check_outcomes(statuses: &[FindingStatus], run: &Run, stage: Stage) -> Result<(), String> {
        if stage == Stage::Finish {
            ensure_finish_takes_findings(run)?;
        } else if stage != Stage::Check && build_rework(run, stage).is_none() {
            return Err(format!(
                "Finding outcomes are set in Check or Finish, or in Build during a Rework; the run is in {}",
                stage.name()
            ));
        }
        for status in statuses {
            if run.status == RunStatus::Done && status.state == FindingState::Open {
                return Err(format!(
                    "{} cannot be reopened: {DONE_REOPENS_NO_FINDINGS}",
                    status.id
                ));
            }
            if stage == Stage::Build && status.state != FindingState::Fixed {
                return Err(format!(
                    "In Build only fixed can be set; {} is for Check",
                    status.id
                ));
            }
            if stage == Stage::Finish && status.state == FindingState::Fixed {
                return Err(format!(
                    "{} cannot be set to fixed in Finish, because fixes come from a Rework: start one with `jidoka run rework`, or set dismissed or deferred with a reason",
                    status.id
                ));
            }
        }
        Ok(())
    }

    /// Refuses the new Findings when the run's status and `stage` take none, or the run would hold too many.
    fn check_new(&self, run: &Run, stage: Stage) -> Result<(), String> {
        if run.status == RunStatus::Done {
            // A done run takes only review follow-ups, for a Rework from done (ADR-0044).
            run.check_takes_late_review()?;
            if let Some(other) = self
                .new
                .iter()
                .find(|f| ![REVIEW_FINDING_CHECK, USER_FINDING_CHECK].contains(&f.check.as_str()))
            {
                return Err(format!(
                    "A done run takes only {REVIEW_FINDING_CHECK} and {USER_FINDING_CHECK} Findings, not {:?}",
                    other.check
                ));
            }
        }
        if stage == Stage::Finish {
            ensure_finish_takes_findings(run)?;
        } else if stage != Stage::Check && build_rework(run, stage).is_none() {
            return Err(format!(
                "Findings are recorded in Check or Finish, or in Build during a Rework; the run is in {}",
                stage.name()
            ));
        }
        if run.findings.len() + self.new.len() > MAX_FINDINGS_PER_RUN {
            return Err(format!(
                "A run can hold at most {MAX_FINDINGS_PER_RUN} findings"
            ));
        }
        for link in self.new.iter().filter_map(|f| f.review_comment.as_deref()) {
            check_own_pull_request(run, link)?;
        }
        Ok(())
    }

    /// Records the new Findings and applies the outcomes. Returns a note for each new Finding left out because
    /// its review comment is already recorded on the run.
    pub(super) fn apply(self, run: &mut Run, ctx: &FindingsContext) -> Result<Vec<String>, String> {
        let FindingsContext { stage, at, git } = *ctx;
        let head = |run: &Run| run.worktree_head(git);
        let mut notes = Vec::new();
        record_answers(run, &self.answers, at)?;
        if !self.new.is_empty() {
            self.check_new(run, stage)?;
            let rework = build_rework(run, stage);
            let reviewed_commit = head(run)?;
            let mut number = run
                .findings
                .iter()
                .filter_map(|finding| finding.id.strip_prefix('F')?.parse::<u32>().ok())
                .max()
                .unwrap_or(0);
            for finding in self.new {
                let review_comment = match finding.review_comment {
                    Some(url) => {
                        if let Some(known) = finding_with_comment(run, &url) {
                            notes.push(format!(
                                "{known} already records review comment {url}, so it was not recorded again"
                            ));
                            continue;
                        }
                        Some(ReviewComment::new(url))
                    }
                    None => None,
                };
                number += 1;
                run.findings.push(Finding {
                    id: format!("F{number}"),
                    check: finding.check,
                    location: finding.location,
                    text: finding.text,
                    reviewed_commit: reviewed_commit.clone(),
                    rework,
                    state: FindingState::Open,
                    reason: None,
                    fix_commit: None,
                    at,
                    resolved_at: None,
                    review_comment,
                });
            }
        }
        if self.statuses.is_empty() {
            return Ok(notes);
        }
        Self::check_outcomes(&self.statuses, run, stage)?;
        let fix_commit = if self
            .statuses
            .iter()
            .any(|status| status.state == FindingState::Fixed)
        {
            Some(head(run)?)
        } else {
            None
        };
        for status in self.statuses {
            let finding = run
                .findings
                .iter_mut()
                .find(|finding| finding.id == status.id)
                .ok_or_else(|| format!("No finding {} is recorded on this run", status.id))?;
            finding.state = status.state;
            finding.reason = status.reason;
            finding.resolved_at = (status.state != FindingState::Open).then_some(at);
            finding.fix_commit = if status.state == FindingState::Fixed {
                fix_commit.clone()
            } else {
                None
            };
        }
        Ok(notes)
    }
}

/// Records on each Finding's review comment whether it was answered.
///
/// A posted reply sets `replied_at` once. Success sets `answered_at` and clears the error; a failure keeps the error
/// and an earlier `answered_at`.
fn record_answers(run: &mut Run, answers: &[ReviewAnswer], at: u64) -> Result<(), String> {
    for answer in answers {
        let comment = run
            .findings
            .iter_mut()
            .find(|finding| finding.id == answer.id)
            .and_then(|finding| finding.review_comment.as_mut())
            .ok_or_else(|| {
                format!(
                    "No finding {} with a review comment is recorded on this run",
                    answer.id
                )
            })?;
        if answer.replied || answer.error.is_none() {
            comment.replied_at.get_or_insert(at);
        }
        match &answer.error {
            None => {
                comment.answered_at = Some(at);
                comment.answer_error = None;
            }
            Some(error) => comment.answer_error = Some(error.clone()),
        }
    }
    Ok(())
}

/// Refuses a review comment of another pull request than the run's, or on a run without one.
fn check_own_pull_request(run: &Run, link: &str) -> Result<(), String> {
    let comment = CommentLink::parse(link)?;
    let pr = run.pr.as_deref().ok_or_else(|| {
        format!("Review comment {link} cannot be recorded: the run has no pull request recorded")
    })?;
    if pull_request_key(pr) != comment.pull_request {
        return Err(format!(
            "Review comment {link} is on another pull request than the run's {pr}"
        ));
    }
    Ok(())
}

/// The id of the recorded Finding whose review comment is the one `link` names.
fn finding_with_comment<'a>(run: &'a Run, link: &str) -> Option<&'a str> {
    let wanted = CommentLink::parse(link).ok()?;
    run.findings
        .iter()
        .find(|finding| {
            finding.review_comment.as_ref().is_some_and(|comment| {
                CommentLink::parse(&comment.url).is_ok_and(|known| known == wanted)
            })
        })
        .map(|finding| finding.id.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::{
        parse_update,
        tests::{finding, sample_run},
    };
    use std::path::Path;

    struct FixedGit;
    impl crate::git::Git for FixedGit {
        fn git(&self, _: &Path, _: &[&str]) -> Result<String, String> {
            Ok("abc1234".into())
        }
    }

    fn run_in(stage: Stage) -> Run {
        let mut run = sample_run();
        run.stage = stage;
        run.worktree = Some("/work/wt".into());
        run
    }

    fn parsed(options: &[&str]) -> FindingsUpdate {
        parse_update(options).unwrap().findings
    }

    fn validated(options: &[&str]) -> Result<(), String> {
        parse_update(options)?.findings.validate()
    }

    fn apply(update: FindingsUpdate, run: &mut Run, stage: Stage) -> Result<Vec<String>, String> {
        update.apply(
            run,
            &FindingsContext {
                stage,
                at: 7,
                git: &FixedGit,
            },
        )
    }

    #[test]
    fn findings_are_only_recorded_in_check() {
        let mut run = run_in(Stage::Build);
        let update = parsed(&["--finding", "security", "-", "Leak"]);
        let error = apply(update, &mut run, Stage::Build).unwrap_err();
        assert!(error.contains("recorded in Check or Finish, or in Build during a Rework"));
    }

    #[test]
    fn findings_are_recorded_in_build_during_a_rework() {
        let mut run = run_in(Stage::Build);
        run.rework = Some(1);
        let update = parsed(&["--finding", "security", "-", "Late"]);
        apply(update, &mut run, Stage::Build).unwrap();
        assert_eq!(run.findings[0].rework, Some(1));
        assert_eq!(run.findings[0].state, FindingState::Open);
        assert_eq!(run.stage, Stage::Build);
    }

    #[test]
    fn ids_continue_after_existing_ones() {
        let mut run = run_in(Stage::Check);
        run.findings = vec![finding("F1"), finding("F4")];
        let update = parsed(&["--finding", "security", "src/a.rs:1", "More"]);
        apply(update, &mut run, Stage::Check).unwrap();
        let added = &run.findings[2];
        assert_eq!(added.id, "F5");
        assert_eq!(added.location.as_deref(), Some("src/a.rs:1"));
        assert_eq!(added.reviewed_commit, "abc1234");
    }

    #[test]
    fn limits_apply_per_update_and_per_run() {
        let new = |count: usize| FindingsUpdate {
            new: (0..count)
                .map(|_| NewFinding {
                    check: "security".into(),
                    location: None,
                    text: "Leak".into(),
                    review_comment: None,
                })
                .collect(),
            ..FindingsUpdate::default()
        };
        assert!(new(MAX_FINDINGS_PER_UPDATE).validate().is_ok());
        assert!(new(MAX_FINDINGS_PER_UPDATE + 1).validate().is_err());

        let mut run = run_in(Stage::Check);
        run.findings = (1..=MAX_FINDINGS_PER_RUN)
            .map(|number| finding(&format!("F{number}")))
            .collect();
        let error = apply(new(1), &mut run, Stage::Check).unwrap_err();
        assert!(error.contains("at most"));
    }

    #[test]
    fn validate_refuses_unknown_checks_and_bad_reasons() {
        let unknown = validated(&["--finding", "nope", "-", "Bug"]).unwrap_err();
        assert!(unknown.contains("security, review, user"), "{unknown}");
        assert!(validated(&["--finding", "security", "-", "Leak"]).is_ok());
        assert!(validated(&["--finding-status", "F1=dismissed"]).is_err());
        assert!(validated(&["--finding-status", "F1=deferred"]).is_err());
        assert!(validated(&["--finding-status", "F1=dismissed:fine"]).is_ok());
        assert!(validated(&["--finding-status", "F1=deferred:later"]).is_ok());
        assert!(validated(&["--finding-status", "F1=fixed:why"]).is_err());
        assert!(validated(&["--finding-status", "F1=open:why"]).is_err());
        assert!(validated(&["--finding-status", "F1=fixed"]).is_ok());
    }

    #[test]
    fn build_accepts_only_fixed_during_a_rework() {
        let mut run = run_in(Stage::Build);
        run.findings = vec![finding("F1")];
        let fixed = || parsed(&["--finding-status", "F1=fixed"]);
        let error = apply(fixed(), &mut run, Stage::Build).unwrap_err();
        assert!(error.contains("outcomes are set in Check"));

        run.rework = Some(1);
        let deferred = parsed(&["--finding-status", "F1=deferred:later"]);
        let error = apply(deferred, &mut run, Stage::Build).unwrap_err();
        assert!(error.contains("only fixed"));

        apply(fixed(), &mut run, Stage::Build).unwrap();
        assert_eq!(run.findings[0].state, FindingState::Fixed);
        assert_eq!(run.findings[0].fix_commit.as_deref(), Some("abc1234"));
        assert_eq!(run.findings[0].resolved_at, Some(7));
    }

    #[test]
    fn outcomes_in_check_record_reason_and_unknown_ids_fail() {
        let mut run = run_in(Stage::Check);
        run.findings = vec![finding("F1")];
        let missing = parsed(&["--finding-status", "F9=fixed"]);
        assert!(apply(missing, &mut run, Stage::Check).is_err());
        let deferred = parsed(&["--finding-status", "F1=deferred:not worth it"]);
        apply(deferred, &mut run, Stage::Check).unwrap();
        assert_eq!(run.findings[0].reason.as_deref(), Some("not worth it"));
        assert_eq!(run.findings[0].fix_commit, None);
    }

    #[test]
    fn a_rework_tags_earlier_open_findings_but_not_resolved_ones() {
        let mut run = run_in(Stage::Check);
        run.mode = Some(crate::run::Mode::Balanced);
        let mut fixed = finding("F2");
        fixed.state = FindingState::Fixed;
        run.findings = vec![finding("F1"), fixed];
        let update = parsed(&["--finding", "security", "-", "Another"]);
        apply(update, &mut run, Stage::Check).unwrap();
        run.leave(
            crate::run::Exit::Rework {
                findings: ["F1", "F3"]
                    .map(|id| crate::run::ClassifiedFinding {
                        id: id.into(),
                        classification: crate::run::FindingClassification::Wording,
                    })
                    .into(),
                decision: None,
                to: Stage::Build,
                head: "abc1234".into(),
            },
            10,
        )
        .unwrap();
        let tagged: Vec<_> = run.findings.iter().map(|f| f.rework).collect();
        assert_eq!(tagged, [Some(1), None, Some(1)]);
    }

    #[test]
    fn json_keeps_its_field_names_and_rejects_unknown_keys() {
        let update: crate::run::UpdateRun = serde_json::from_str(
            r#"{"findings":[{"check":"security","text":"Leak"}],"finding_status":[{"id":"F1","state":"open"}]}"#,
        )
        .unwrap();
        assert_eq!(update.findings.new.len(), 1);
        assert_eq!(update.findings.statuses.len(), 1);
        let json = serde_json::to_value(&update).unwrap();
        assert!(json["findings"].is_array() && json["finding_status"].is_array());
        let unknown = serde_json::from_str::<crate::run::UpdateRun>(r#"{"bogus":1}"#);
        assert!(unknown.is_err());
    }

    #[test]
    fn review_answers_record_when_a_comment_was_answered_or_why_not() {
        let mut run = run_in(Stage::Finish);
        let mut first = finding("F1");
        first.review_comment = Some(ReviewComment::new(
            "https://github.com/o/r/pull/7#discussion_r1".into(),
        ));
        let mut second = first.clone();
        second.id = "F2".into();
        second.review_comment.as_mut().unwrap().answered_at = Some(3);
        run.findings = vec![first, second, finding("F3")];
        let update: crate::run::UpdateRun = serde_json::from_str(
            r#"{"review_answers":[{"id":"F1"},{"id":"F2","replied":true,"error":"GitHub was down"}]}"#,
        )
        .unwrap();
        update.validate().unwrap();
        apply(update.findings, &mut run, Stage::Finish).unwrap();
        let comment = |index: usize| run.findings[index].review_comment.clone().unwrap();
        assert_eq!(
            (comment(0).answered_at, comment(0).answer_error),
            (Some(7), None)
        );
        // A failure keeps an earlier answer's time; a reply posted before it is recorded, so it is not posted again.
        assert_eq!(
            (comment(1).answered_at, comment(1).answer_error.as_deref()),
            (Some(3), Some("GitHub was down"))
        );
        assert_eq!(
            (comment(0).replied_at, comment(1).replied_at),
            (Some(7), Some(7))
        );

        let without_comment: crate::run::UpdateRun =
            serde_json::from_str(r#"{"review_answers":[{"id":"F3"}]}"#).unwrap();
        let error = apply(without_comment.findings, &mut run, Stage::Finish).unwrap_err();
        assert!(error.contains("F3 with a review comment"), "{error}");
    }
}
