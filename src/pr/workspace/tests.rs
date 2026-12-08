//! The run updates that the reports of `pr open` and `pr sync` send.

use super::*;
use crate::run::{
    FindingState, ReviewComment, parse_update,
    tests::{finding, sample_run},
};

/// The JSON body of an update, as `POST /api/runs/{id}` receives it.
fn body(update: &UpdateRun) -> serde_json::Value {
    serde_json::to_value(update).unwrap()
}

#[test]
fn each_report_sets_its_activity_and_an_opened_report_the_pull_request() {
    let url = "https://github.com/o/r/pull/7";
    let base = || "develop".to_string();
    let cases = [
        (
            PrReport::Opened {
                pull_request: url.into(),
                answers: Vec::new(),
            },
            vec!["--pr", url, "--activity", "Opened pull request"],
        ),
        (
            PrReport::BaseMerged { base: base() },
            vec!["--activity", "Merged develop into the branch"],
        ),
        (
            PrReport::BaseNeedsVerification { base: base() },
            vec!["--activity", "Merged develop: verification needed"],
        ),
        (
            PrReport::BaseConflicts { base: base() },
            vec!["--activity", "Merging develop: conflicts to resolve"],
        ),
    ];
    for (report, options) in cases {
        let update = report.update();
        update.validate().unwrap();
        assert_eq!(
            body(&update),
            body(&parse_update(&options).unwrap()),
            "{report:?}"
        );
    }
}

#[test]
fn an_opened_report_with_an_unusable_url_is_refused_before_it_is_sent() {
    let update = PrReport::Opened {
        pull_request: "not a url".into(),
        answers: Vec::new(),
    }
    .update();
    assert!(update.validate().is_err());
}

#[test]
fn only_the_unanswered_review_comments_of_fixed_findings_are_left_to_answer() {
    let link = |id: u32| format!("https://github.com/o/r/pull/7#discussion_r{id}");
    let review = |id: &str, state: FindingState, answered: bool| {
        let mut finding = finding(id);
        finding.state = state;
        finding.fix_commit = (state == FindingState::Fixed).then(|| "abc1234".into());
        let mut comment = ReviewComment::new(link(id[1..].parse().unwrap()));
        comment.answered_at = answered.then_some(5);
        finding.review_comment = Some(comment);
        finding
    };
    let mut failed = review("F6", FindingState::Fixed, false);
    failed.review_comment.as_mut().unwrap().answer_error = Some("GitHub was down".into());
    let mut without_link = finding("F7");
    without_link.state = FindingState::Fixed;
    without_link.fix_commit = Some("abc1234".into());
    let mut run = sample_run();
    run.findings = vec![
        review("F1", FindingState::Open, false),
        review("F2", FindingState::Dismissed, false),
        review("F3", FindingState::Deferred, false),
        review("F4", FindingState::Fixed, true),
        review("F5", FindingState::Fixed, false),
        failed,
        without_link,
    ];
    let left: Vec<_> = PrRun::from_run("100", &run)
        .unanswered
        .into_iter()
        .map(|comment| (comment.finding, comment.url))
        .collect();
    // A failed answer is tried again.
    assert_eq!(
        left,
        [("F5".to_string(), link(5)), ("F6".to_string(), link(6))]
    );
}
