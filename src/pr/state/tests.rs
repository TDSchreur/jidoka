//! The refresh pass and the Pull request state rule against a real run store and a fake pull request host.

use super::*;
use crate::pr::host::{FakeHost, Head};
use crate::run::{RunStatus, RunStore, Stage, UpdateRun};
use crate::test_support::{TestDir, advance_to, new_run};

const PR: &str = "https://github.com/o/r/pull/7";

fn store() -> (TestDir, RunStore) {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    (dir, store)
}

fn run_with_pr(store: &RunStore, pr: &str) -> String {
    run_with_pr_in(store, pr, Stage::Finish)
}

fn run_with_pr_in(store: &RunStore, pr: &str, stage: Stage) -> String {
    let run = new_run(store, "t");
    let update: UpdateRun = serde_json::from_str(&format!(r#"{{"pr":"{pr}"}}"#)).unwrap();
    advance_to(store, &run.id, stage);
    store.update(&run.id, update).unwrap();
    run.id
}

fn stored(store: &RunStore, id: &str) -> Option<PrStatus> {
    store
        .list()
        .unwrap()
        .into_iter()
        .find(|run| run.id == id)
        .unwrap()
        .pr_status
}

#[test]
fn merged_is_final_and_others_are_checked_again_after_a_minute() {
    let (_dir, store) = store();
    run_with_pr(&store, PR);
    let host = FakeHost::states(&[PrState::Open, PrState::Merged]);
    refresh(&store, &host, 0).unwrap();
    // Within the minute nothing is asked again.
    assert_eq!(refresh(&store, &host, 59_999).unwrap(), 0);
    // After it, the open one is, and it has been merged.
    assert_eq!(refresh(&store, &host, 60_000).unwrap(), 1);
    // Merged is never asked again, however much later.
    assert_eq!(refresh(&store, &host, 10_000_000).unwrap(), 0);
    assert_eq!(host.calls(), [format!("state {PR}"), format!("state {PR}")]);
}

#[test]
fn a_problem_is_stored_as_unknown_with_its_reason_and_tried_again() {
    let (_dir, store) = store();
    let id = run_with_pr(&store, PR);
    let closed = Head {
        state: PrState::Closed,
        commit: "abc1234".into(),
        branch: "feature".into(),
    };
    let host = FakeHost::new(vec![Err("The tool is not installed.".into()), Ok(closed)]);
    refresh(&store, &host, 0).unwrap();
    let unknown = stored(&store, &id).unwrap();
    assert_eq!(unknown.state, PrState::Unknown);
    assert_eq!(
        unknown.reason.as_deref(),
        Some("The tool is not installed.")
    );
    refresh(&store, &host, 60_000).unwrap();
    assert_eq!(stored(&store, &id).unwrap().state, PrState::Closed);
}

#[test]
fn a_new_pull_request_url_is_checked_at_once_and_runs_without_one_are_left_alone() {
    let (_dir, store) = store();
    let id = run_with_pr(&store, PR);
    new_run(&store, "no pr");
    let host = FakeHost::states(&[PrState::Merged, PrState::Draft]);
    assert_eq!(refresh(&store, &host, 0).unwrap(), 1);
    // The Run now records another pull request: its stored state is for the old URL, so it is read again.
    let other = "https://github.com/o/r/pull/8";
    let update: UpdateRun = serde_json::from_str(&format!(r#"{{"pr":"{other}"}}"#)).unwrap();
    store.update(&id, update).unwrap();
    assert_eq!(refresh(&store, &host, 1).unwrap(), 1);
    let status = stored(&store, &id).unwrap();
    assert_eq!((status.url.as_str(), status.state), (other, PrState::Draft));
}

fn run_waiting_for_ci(store: &RunStore) -> String {
    let id = run_with_pr(store, PR);
    let update: UpdateRun = serde_json::from_str(r#"{"activity":"Waiting for CI"}"#).unwrap();
    store.update(&id, update).unwrap();
    id
}

fn the_run(store: &RunStore, id: &str) -> crate::run::Run {
    store
        .list()
        .unwrap()
        .into_iter()
        .find(|run| run.id == id)
        .unwrap()
}

#[test]
fn a_merged_pull_request_finishes_the_run_and_clears_its_activity() {
    let (_dir, store) = store();
    let id = run_waiting_for_ci(&store);
    refresh(&store, &FakeHost::states(&[PrState::Merged]), 0).unwrap();
    let run = the_run(&store, &id);
    assert_eq!((run.stage, run.status), (Stage::Finish, RunStatus::Done));
    assert_eq!(run.activity, None);
    assert_eq!(run.summaries[&Stage::Finish], "Pull request merged");
    assert_eq!(
        run.completion,
        Some(crate::run::Completion::Merged { url: PR.into() })
    );
}

#[test]
fn syncing_one_run_reads_the_host_now_even_when_the_state_is_recent() {
    let (_dir, store) = store();
    let id = run_waiting_for_ci(&store);
    let host = FakeHost::states(&[PrState::Open, PrState::Merged]);
    refresh(&store, &host, 0).unwrap();
    let (status, _) = sync_run(&store, &host, &crate::git::RealGit, &id, 1)
        .unwrap()
        .unwrap();
    assert_eq!(status.state, PrState::Merged);
    assert_eq!(stored(&store, &id).unwrap().checked_at, 1);
    assert_eq!(stored(&store, &id).unwrap().state, PrState::Merged);
    assert_eq!(the_run(&store, &id).status, RunStatus::Done);
    assert_eq!(host.calls().len(), 2);
}

/// Replaces the PR while the host request is in flight.
struct ReplacingHost<'a> {
    store: &'a RunStore,
    id: &'a str,
    state: PrState,
}

impl PrHost for ReplacingHost<'_> {
    fn state(&self, _url: &str) -> Result<PrState, ToolProblem> {
        let update: UpdateRun =
            serde_json::from_str(r#"{"pr":"https://github.com/o/r/pull/8"}"#).unwrap();
        self.store.update(self.id, update).unwrap();
        Ok(self.state)
    }

    fn head(&self, _url: &str) -> Result<Head, ToolProblem> {
        panic!("the refresh reads only the state")
    }

    fn recorded(
        &self,
        _origin: &crate::pr::host::Origin,
        _url: &str,
    ) -> Result<crate::pr::host::RecordedPr, ToolProblem> {
        panic!("the refresh reads only the state")
    }

    fn find_open(
        &self,
        _dir: &std::path::Path,
        _origin: &crate::pr::host::Origin,
        _branch: &str,
    ) -> Result<Option<crate::pr::host::OpenPr>, ToolProblem> {
        panic!("the refresh reads only the state")
    }

    fn check_new(
        &self,
        _origin: &crate::pr::host::Origin,
        _pr: &crate::pr::host::NewPr,
    ) -> Result<(), ToolProblem> {
        panic!("the refresh reads only the state")
    }

    fn create(
        &self,
        _dir: &std::path::Path,
        _origin: &crate::pr::host::Origin,
        _pr: &crate::pr::host::NewPr,
    ) -> Result<String, ToolProblem> {
        panic!("the refresh reads only the state")
    }

    fn check_body(
        &self,
        _origin: &crate::pr::host::Origin,
        _body_file: &std::path::Path,
    ) -> Result<(), ToolProblem> {
        panic!("the refresh reads only the state")
    }

    fn update_body(
        &self,
        _origin: &crate::pr::host::Origin,
        _url: &str,
        _body_file: &std::path::Path,
    ) -> Result<(), ToolProblem> {
        panic!("the refresh reads only the state")
    }

    fn reply_to_review_comment(&self, _link: &str, _reply: &str) -> Result<(), ToolProblem> {
        panic!("the refresh reads only the state")
    }

    fn resolve_review_comment(&self, _link: &str) -> Result<(), ToolProblem> {
        panic!("the refresh reads only the state")
    }

    fn watch(
        &self,
        _url: &str,
        _options: &crate::pr::wait::Options,
        _clock: &dyn crate::pr::wait::Clock,
        _activity: &mut dyn FnMut(&str),
        _progress: &mut dyn FnMut(&str),
    ) -> Result<crate::pr::wait::Waited, ToolProblem> {
        panic!("the refresh reads only the state")
    }
}

#[test]
fn superseded_host_results_do_not_change_the_run_or_its_cached_status() {
    for state in [PrState::Merged, PrState::Closed] {
        let (_dir, store) = store();
        let id = run_with_pr(&store, PR);
        let host = ReplacingHost {
            store: &store,
            id: &id,
            state,
        };
        refresh(&store, &host, 123).unwrap();
        let run = the_run(&store, &id);
        assert_eq!(run.pr.as_deref(), Some("https://github.com/o/r/pull/8"));
        assert_eq!(run.status, RunStatus::Running);
        assert_eq!(run.pr_status, None);
    }
}

#[test]
fn one_rule_decides_which_pull_request_state_wins() {
    let status = |state, checked_at| PrStatus {
        url: PR.into(),
        state,
        reason: None,
        checked_at,
        worktree_in_merge: crate::pr::state::WorktreeInMerge::Contained,
    };
    let merged = status(PrState::Merged, 20);
    assert!(!status(PrState::Open, 21).supersedes(&merged));
    assert!(status(PrState::Merged, 21).supersedes(&merged));
    assert!(!status(PrState::Closed, 19).supersedes(&status(PrState::Open, 20)));
    assert!(status(PrState::Open, 21).supersedes(&status(PrState::Closed, 20)));
    assert!(status(PrState::Closed, 20).supersedes(&status(PrState::Open, 20)));
    assert!(!status(PrState::Open, 20).supersedes(&status(PrState::Closed, 20)));
    assert!(!status(PrState::Draft, 20).supersedes(&status(PrState::Open, 20)));
    let other = PrStatus {
        url: "https://github.com/o/r/pull/8".into(),
        ..status(PrState::Open, 1)
    };
    assert!(other.supersedes(&merged));
}

#[test]
fn older_and_tied_results_cannot_overwrite_newer_or_terminal_results() {
    use crate::run::PrResult;
    let (_dir, store) = store();
    let id = run_with_pr(&store, PR);
    let status = |state, checked_at| PrStatus {
        url: PR.into(),
        state,
        reason: None,
        checked_at,
        worktree_in_merge: crate::pr::state::WorktreeInMerge::Contained,
    };
    assert_eq!(
        store
            .record_pr_result(&id, status(PrState::Open, 20))
            .unwrap(),
        PrResult::Accepted { changed: false }
    );
    assert_eq!(
        store
            .record_pr_result(&id, status(PrState::Closed, 19))
            .unwrap(),
        PrResult::Discarded
    );
    assert_eq!(
        store
            .record_pr_result(&id, status(PrState::Closed, 20))
            .unwrap(),
        PrResult::Accepted { changed: true }
    );
    assert_eq!(
        store
            .record_pr_result(&id, status(PrState::Open, 20))
            .unwrap(),
        PrResult::Discarded
    );
    assert_eq!(
        store
            .record_pr_result(&id, status(PrState::Merged, 20))
            .unwrap(),
        PrResult::Accepted { changed: true }
    );
    assert_eq!(
        store
            .record_pr_result(&id, status(PrState::Open, 21))
            .unwrap(),
        PrResult::Discarded
    );
    assert_eq!(stored(&store, &id).unwrap().state, PrState::Merged);
    assert_eq!(
        store
            .record_pr_result("999999999", status(PrState::Open, 22))
            .unwrap(),
        PrResult::Missing
    );
}

#[test]
fn repeated_merged_observation_reconciles_after_entering_finish() {
    use crate::run::PrResult;
    let (_dir, store) = store();
    let id = run_with_pr_in(&store, PR, Stage::Build);
    let status = PrStatus {
        url: PR.into(),
        state: PrState::Merged,
        reason: None,
        checked_at: 20,
        worktree_in_merge: crate::pr::state::WorktreeInMerge::Contained,
    };
    assert_eq!(
        store.record_pr_result(&id, status.clone()).unwrap(),
        PrResult::Accepted { changed: false }
    );
    advance_to(&store, &id, Stage::Finish);
    assert_eq!(
        store.record_pr_result(&id, status.clone()).unwrap(),
        PrResult::Accepted { changed: true }
    );
    assert_eq!(
        store.record_pr_result(&id, status).unwrap(),
        PrResult::Accepted { changed: false }
    );
    assert_eq!(the_run(&store, &id).status, RunStatus::Done);
}

/// Keeps the states the CLI records and answers with `changed`.
struct Recorder {
    recorded: std::cell::RefCell<Vec<(String, PrStatus)>>,
    changed: Result<bool, String>,
}

impl PrStateRecorder for Recorder {
    fn record_pr_state(&self, id: &str, status: &PrStatus) -> Result<bool, String> {
        self.recorded
            .borrow_mut()
            .push((id.to_owned(), status.clone()));
        self.changed.clone()
    }
}

#[test]
fn applying_a_state_records_it_for_the_run_and_says_whether_the_run_changed() {
    let recorder = Recorder {
        recorded: std::cell::RefCell::default(),
        changed: Ok(true),
    };
    assert_eq!(
        apply(
            &recorder,
            "42",
            PR,
            PrState::Merged,
            WorktreeInMerge::Contained,
            1_000
        ),
        Ok(true)
    );
    assert_eq!(
        recorder.recorded.into_inner(),
        [(
            "42".to_owned(),
            PrStatus {
                url: PR.into(),
                state: PrState::Merged,
                reason: None,
                checked_at: 1_000,
                worktree_in_merge: crate::pr::state::WorktreeInMerge::Contained,
            }
        )]
    );
    let refused = Recorder {
        recorded: std::cell::RefCell::default(),
        changed: Err("no dashboard".into()),
    };
    assert_eq!(
        apply(
            &refused,
            "42",
            PR,
            PrState::Closed,
            WorktreeInMerge::Contained,
            1_000
        ),
        Err("no dashboard".into())
    );
}

/// The merged state of the pull request at `PR`, and whether it held the worktree HEAD.
fn merged(worktree_in_merge: WorktreeInMerge) -> PrStatus {
    PrStatus {
        url: PR.into(),
        state: PrState::Merged,
        reason: None,
        checked_at: 20,
        worktree_in_merge,
    }
}

/// A running run in `stage` during Rework 1, which started in Finish with the pull request recorded.
fn reworked_run(store: &RunStore, stage: Stage) -> crate::run::Run {
    let mut run = new_run(store, "t");
    run.pr = Some(PR.into());
    run.worktree = Some("/nowhere".into());
    run.stage = stage;
    run.rework = Some(1);
    run.rework_history.push(
        serde_json::from_value(serde_json::json!({
            "number": 1, "at": 5, "from": "finish", "to": "build", "findings": [], "classification": "wording"
        }))
        .unwrap(),
    );
    run
}

fn assert_merged_during_rework(run: &crate::run::Run) {
    assert_eq!(run.status, RunStatus::Blocked);
    assert_eq!(
        run.blocking_reason.as_deref(),
        Some(
            "Pull request merged during Rework 1; its fixes are not in it. Choose a follow-up pull request or discard the run."
        )
    );
    assert_eq!(
        run.block_source,
        Some(crate::run::LifecycleSource::PullRequest)
    );
    assert_eq!(
        run.merged_during_rework,
        Some(crate::run::MergedDuringRework {
            url: PR.into(),
            rework: 1
        })
    );
    assert_eq!(run.completion, None);
}

#[test]
fn a_merge_during_a_rework_blocks_the_run_and_never_completes_it() {
    let (_dir, store) = store();
    for stage in [Stage::Define, Stage::Build, Stage::Check] {
        let mut run = reworked_run(&store, stage);
        assert_eq!(
            follow_up(&mut run, &merged(WorktreeInMerge::Contained), 30),
            Ok(true),
            "{stage:?}"
        );
        assert_merged_during_rework(&run);
        let shown = crate::run::inspect::render(&run, crate::run::AgentLiveness::Unknown);
        assert!(
            shown.contains("Pull request merged during Rework 1"),
            "{shown}"
        );
        assert!(
            shown.contains("Merged early  during Rework 1, without its fixes"),
            "{shown}"
        );
        // The user chose a follow-up pull request; back in Finish the same merge still does not complete the run.
        run.status = RunStatus::Running;
        run.stage = Stage::Finish;
        assert_eq!(
            follow_up(&mut run, &merged(WorktreeInMerge::Contained), 40),
            Ok(false)
        );
        assert_eq!(run.status, RunStatus::Running);
        assert_eq!(run.completion, None);
    }
}

#[test]
fn a_merge_in_finish_after_a_rework_completes_the_run_only_with_the_worktree_head() {
    let (_dir, store) = store();
    let run = reworked_run(&store, Stage::Finish);
    let mut lacking = run.clone();
    assert_eq!(
        follow_up(&mut lacking, &merged(WorktreeInMerge::Missing), 30),
        Ok(true)
    );
    assert_merged_during_rework(&lacking);
    let mut carrying = run;
    assert_eq!(
        follow_up(&mut carrying, &merged(WorktreeInMerge::Contained), 30),
        Ok(true)
    );
    assert_eq!(carrying.status, RunStatus::Done);
    assert_eq!(
        carrying.completion,
        Some(crate::run::Completion::Merged { url: PR.into() })
    );
}

#[test]
fn a_merged_head_the_worktree_lacks_is_fetched_before_it_is_compared() {
    use crate::git::fixture::{TestGit, real_path, run_git};
    let root = tempfile::TempDir::new().unwrap();
    let root = real_path(root.path());
    let origin = root.join("origin.git");
    let (wt, other) = (root.join("wt"), root.join("other"));
    for dir in [&origin, &wt] {
        std::fs::create_dir(dir).unwrap();
    }
    run_git(&origin, &["init", "-q", "--bare", "-b", "feature"]);
    run_git(&wt, &["init", "-q", "-b", "feature"]);
    run_git(&wt, &["remote", "add", "origin", origin.to_str().unwrap()]);
    run_git(&wt, &["commit", "-q", "--allow-empty", "-m", "rework"]);
    run_git(&wt, &["push", "-q", "origin", "feature"]);
    // The host updated the branch with its base before the merge: a commit only origin has.
    run_git(
        &root,
        &[
            "clone",
            "-q",
            origin.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    run_git(
        &other,
        &["commit", "-q", "--allow-empty", "-m", "update branch"],
    );
    run_git(&other, &["push", "-q", "origin", "feature"]);
    let updated = run_git(&other, &["rev-parse", "HEAD"]);

    let (_dir, store) = store();
    let mut run = reworked_run(&store, Stage::Finish);
    run.worktree = Some(wt.display().to_string());
    let git = TestGit::default();
    assert_eq!(
        worktree_in_merge(&run, &updated, &git),
        WorktreeInMerge::Contained
    );
    assert!(
        git.commands
            .borrow()
            .iter()
            .any(|command| command.iter().any(|arg| arg == "fetch")),
        "the merged head was fetched"
    );
}

#[test]
fn a_merged_head_that_cannot_be_fetched_blocks_the_run_with_a_reason_that_names_it() {
    use crate::git::fixture::{TestGit, run_git};
    let repo = tempfile::TempDir::new().unwrap();
    let dir = repo.path();
    // A worktree without an origin, so the merged head it lacks cannot be fetched.
    run_git(dir, &["init", "-q", "-b", "feature"]);
    run_git(dir, &["commit", "-q", "--allow-empty", "-m", "rework"]);
    let unknown = "0123456789abcdef0123456789abcdef01234567";

    let (_dir, store) = store();
    let mut run = reworked_run(&store, Stage::Finish);
    run.worktree = Some(dir.display().to_string());
    let worktree = worktree_in_merge(&run, unknown, &TestGit::default());
    assert_eq!(worktree, WorktreeInMerge::Unfetched(unknown.into()));

    assert_eq!(follow_up(&mut run, &merged(worktree.clone()), 30), Ok(true));
    assert_eq!(run.status, RunStatus::Blocked);
    let reason = run.blocking_reason.clone().unwrap();
    assert!(
        reason.contains(unknown) && reason.contains("could not be fetched"),
        "{reason}"
    );
    assert!(!reason.contains("its fixes are not in it"), "{reason}");
    assert_eq!(run.completion, None);

    // In Define, Build or Check the fixes are not in the merge whatever its head, so the reason says that.
    let mut building = reworked_run(&store, Stage::Build);
    assert_eq!(follow_up(&mut building, &merged(worktree), 30), Ok(true));
    assert_merged_during_rework(&building);
}

#[test]
fn the_merged_head_is_compared_with_the_worktree_head_only_after_a_rework_from_finish() {
    use crate::git::fixture::{TestGit, run_git};
    let repo = tempfile::TempDir::new().unwrap();
    let dir = repo.path();
    run_git(dir, &["init", "-q", "-b", "feature"]);
    run_git(dir, &["commit", "-q", "--allow-empty", "-m", "pushed"]);
    let pushed = run_git(dir, &["rev-parse", "HEAD"]);
    run_git(dir, &["commit", "-q", "--allow-empty", "-m", "rework"]);
    let head = run_git(dir, &["rev-parse", "HEAD"]);
    // The host merged the branch with the base merged in on top of the worktree HEAD.
    let updated = run_git(
        dir,
        &["commit-tree", "-p", &head, "-m", "update", "HEAD^{tree}"],
    );

    let (_dir, store) = store();
    let mut run = reworked_run(&store, Stage::Finish);
    run.worktree = Some(dir.display().to_string());
    let git = TestGit::default();
    let compared = |merged: &str| worktree_in_merge(&run, merged, &git);
    assert_eq!(compared(&pushed), WorktreeInMerge::Missing);
    assert_eq!(compared(&head), WorktreeInMerge::Contained);
    assert_eq!(compared(&updated), WorktreeInMerge::Contained);
    assert_eq!(compared("not-a-commit"), WorktreeInMerge::Missing);

    // Only after a Rework from Finish is the head read with the state, in one call.
    let host = FakeHost::new(vec![Ok(Head {
        state: PrState::Merged,
        commit: pushed,
        branch: "feature".into(),
    })]);
    assert_eq!(
        read(&host, &git, &run, PR),
        Ok((PrState::Merged, WorktreeInMerge::Missing))
    );
    run.rework_history.clear();
    assert_eq!(
        worktree_in_merge(&run, "not-a-commit", &git),
        WorktreeInMerge::Contained
    );
    assert_eq!(
        read(&host, &git, &run, PR),
        Ok((PrState::Merged, WorktreeInMerge::Contained))
    );
    assert_eq!(host.calls(), [format!("head {PR}"), format!("state {PR}")]);
}
