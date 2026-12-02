//! `jidoka run check` with real git in temporary repositories and a local bare remote.

use super::*;
use crate::git::fixture::{TestGit, real_path, run_git};
use std::fs;
use tempfile::TempDir;

/// A bare remote with `develop`, a clone `repo`, and a worktree `wt` on `feature` with one pushed commit.
struct Fixture {
    _tmp: TempDir,
    root: PathBuf,
    repo: PathBuf,
    wt: PathBuf,
    base: String,
}

impl Fixture {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let root = real_path(tmp.path());
        let remote = root.join("remote.git");
        let repo = root.join("repo");
        let wt = root.join("wt");
        fs::create_dir(&remote).unwrap();
        run_git(&remote, &["init", "-q", "--bare", "-b", "develop"]);
        run_git(
            &root,
            &[
                "clone",
                "-q",
                remote.to_str().unwrap(),
                repo.to_str().unwrap(),
            ],
        );
        run_git(&repo, &["checkout", "-q", "-b", "develop"]);
        fs::write(repo.join("a.txt"), "a\n").unwrap();
        run_git(&repo, &["add", "a.txt"]);
        run_git(&repo, &["commit", "-q", "-m", "base"]);
        run_git(&repo, &["push", "-q", "origin", "develop"]);
        let base = run_git(&repo, &["rev-parse", "HEAD"]);
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feature",
                wt.to_str().unwrap(),
            ],
        );
        fs::write(wt.join("b.txt"), "b\n").unwrap();
        run_git(&wt, &["add", "b.txt"]);
        run_git(&wt, &["commit", "-q", "-m", "feature work"]);
        run_git(&wt, &["push", "-q", "origin", "feature"]);
        Fixture {
            _tmp: tmp,
            root,
            repo,
            wt,
            base,
        }
    }

    fn recorded(&self) -> Recorded {
        Recorded {
            id: "7".into(),
            repository: Some(self.repo.display().to_string()),
            worktree: Some(self.wt.display().to_string()),
            branch: Some("feature".into()),
            base_commit: Some(self.base.clone()),
            workspace_removed: false,
            ..Recorded::default()
        }
    }
}

fn state(report: &Report, name: CheckName) -> &Check {
    report.checks.iter().find(|c| c.check == name).unwrap()
}

fn states(report: &Report) -> Vec<State> {
    report.checks.iter().map(|c| c.state).collect()
}

#[test]
fn a_matching_run_passes_every_check() {
    let fx = Fixture::new();
    let report = check(&fx.recorded(), &TestGit::default());
    assert_eq!(states(&report), vec![State::Matches; 5], "{report:#?}");
    assert!(report.consistent);
    assert_eq!(report.exit_code, 0);
    assert!(report.changes.is_empty());
    assert!(report.unpushed.is_empty());
    let text = render(&report);
    assert!(text.contains("matches the repository"), "{text}");
}

#[test]
fn check_advises_on_dirty_build_without_an_active_ticket() {
    use crate::run::Ticket;

    let fx = Fixture::new();
    let mut run = crate::run::tests::sample_run();
    run.stage = Stage::Build;
    run.id = "7".into();
    run.repository = Some(fx.repo.display().to_string());
    run.worktree = Some(fx.wt.display().to_string());
    run.branch = Some("feature".into());
    run.base_commit = Some(fx.base.clone());
    run.tickets = vec![Ticket {
        reference: "work-1".into(),
        title: "Work".into(),
        status: TicketStatus::Pending,
        work_attempt: 1,
    }];
    let report = |run: &Run| check(&Recorded::from(run.clone()), &TestGit::default());

    let clean = report(&run);
    assert!(
        clean.consistent,
        "Expected a consistent worktree. {clean:#?}"
    );
    assert_eq!(clean.exit_code, 0);
    assert!(
        clean.advisory.is_none(),
        "Expected no advisory for a clean worktree. {clean:#?}"
    );

    fs::write(fx.wt.join("c.txt"), "uncommitted\n").unwrap();
    let dirty = report(&run);
    assert!(
        !dirty.consistent,
        "Expected uncommitted changes to make the run inconsistent. {dirty:#?}"
    );
    assert_eq!(dirty.exit_code, DIFFERS_EXIT);
    let text = render(&dirty);
    assert!(
        text.contains("Advisory: Build has uncommitted changes"),
        "Expected the text to advise on the uncommitted changes. {text}"
    );
    let json = serde_json::to_value(&dirty).unwrap();
    assert!(
        json["advisory"].as_str().is_some_and(|advisory| advisory
            .contains("jidoka run update 7 --ticket-status \"<ref>=in-progress\"")),
        "Expected the JSON advisory to show how to start a ticket. {json:#}"
    );

    run.tickets.push(Ticket {
        reference: "work-2".into(),
        title: "Active work".into(),
        status: TicketStatus::InProgress,
        work_attempt: 2,
    });
    let active = report(&run);
    assert_eq!(active.checks, dirty.checks);
    assert_eq!(active.exit_code, DIFFERS_EXIT);
    assert!(
        serde_json::to_value(&active)
            .unwrap()
            .get("advisory")
            .is_none(),
        "Expected the JSON report to omit the advisory with a ticket in progress. {active:#?}"
    );
    run.tickets.pop();

    run.stage = Stage::Check;
    let checking = report(&run);
    assert!(
        checking.advisory.is_none(),
        "Expected no advisory in Check. {checking:#?}"
    );
    run.stage = Stage::Build;
    run.tickets[0].status = TicketStatus::Done;
    let done = report(&run);
    assert!(
        done.advisory.is_none(),
        "Expected no advisory when every ticket is done. {done:#?}"
    );
    run.tickets[0].status = TicketStatus::Pending;
    run.worktree = None;
    let missing = report(&run);
    assert_eq!(
        state(&missing, CheckName::WorkingTree).state,
        State::Unknown
    );
    assert!(
        missing.advisory.is_none(),
        "Expected no advisory without a recorded worktree. {missing:#?}"
    );
}

#[test]
fn a_base_commit_that_is_not_an_ancestor_differs() {
    let fx = Fixture::new();
    // A commit on develop after the branch started is not in the branch.
    fs::write(fx.repo.join("d.txt"), "d\n").unwrap();
    run_git(&fx.repo, &["add", "d.txt"]);
    run_git(&fx.repo, &["commit", "-q", "-m", "later on develop"]);
    let mut run = fx.recorded();
    run.base_commit = Some(run_git(&fx.repo, &["rev-parse", "HEAD"]));
    let report = check(&run, &TestGit::default());
    let base = state(&report, CheckName::BaseCommit);
    assert_eq!(base.state, State::Differs);
    assert_eq!(base.found, "not an ancestor of HEAD");
}

#[test]
fn a_run_cleaned_up_says_its_worktree_was_removed_not_never_recorded() {
    let fx = Fixture::new();
    let mut run = fx.recorded();
    run.worktree = None;
    run.branch = None;
    run.workspace_removed = true;
    let report = check(&run, &TestGit::default());
    let found = |name| state(&report, name).found.as_str();
    assert_eq!(found(CheckName::Worktree), "removed by run cleanup");
    assert_eq!(found(CheckName::Branch), "removed by run cleanup");
    assert_eq!(
        found(CheckName::BaseCommit),
        "the worktree was removed by run cleanup"
    );
    assert_eq!(
        found(CheckName::WorkingTree),
        "the worktree was removed by run cleanup"
    );
    assert!(
        found(CheckName::Repository).ends_with("the worktree was removed by run cleanup"),
        "repository check found {:?}",
        found(CheckName::Repository)
    );
    assert_eq!(state(&report, CheckName::Worktree).state, State::Unknown);
}

#[test]
fn a_missing_worktree_differs_and_skips_the_checks_that_need_it() {
    let fx = Fixture::new();
    let mut run = fx.recorded();
    run.worktree = Some(fx.root.join("gone").display().to_string());
    let report = check(&run, &TestGit::default());
    assert_eq!(
        states(&report),
        vec![
            State::NotChecked,
            State::Differs,
            State::NotChecked,
            State::NotChecked,
            State::NotChecked
        ],
        "{report:#?}"
    );
    assert_eq!(
        state(&report, CheckName::Worktree).found,
        "the directory does not exist"
    );
    assert_eq!(
        state(&report, CheckName::Branch).found,
        "the recorded worktree is not available"
    );
    assert_eq!(report.exit_code, DIFFERS_EXIT);
}
