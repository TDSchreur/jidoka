//! `jidoka pr open` with real git in temporary repositories (a local bare remote) and a fake host.

use super::*;
use crate::git::fixture::{self, real_path, run_git};
use crate::pr::host::{FakeHost, Host, OpenPr, Origin};
use std::{cell::RefCell, fs, path::Path};
use tempfile::TempDir;

/// A bare remote with `develop`, a clone `repo` (not kept), and a worktree `wt` on a branch `feature` with one commit.
struct Project {
    _dir: TempDir,
    remote: PathBuf,
    wt: PathBuf,
}

impl Project {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = real_path(dir.path());
        let remote = root.join("remote.git");
        fs::create_dir(&remote).unwrap();
        run_git(&remote, &["init", "-q", "--bare", "-b", "develop"]);
        let seed = root.join("seed");
        fs::create_dir(&seed).unwrap();
        run_git(&seed, &["init", "-q", "-b", "develop"]);
        run_git(&seed, &["commit", "-q", "--allow-empty", "-m", "first"]);
        run_git(
            &seed,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        run_git(&seed, &["push", "-q", "origin", "develop"]);
        let repo = root.join("repo");
        run_git(
            &root,
            &[
                "clone",
                "-q",
                remote.to_str().unwrap(),
                repo.to_str().unwrap(),
            ],
        );
        let wt = root.join("wt");
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feature",
                wt.to_str().unwrap(),
                "origin/develop",
            ],
        );
        run_git(&wt, &["commit", "-q", "--allow-empty", "-m", "work"]);
        Self {
            _dir: dir,
            remote,
            wt,
        }
    }

    fn remote_branch(&self, branch: &str) -> Option<String> {
        fixture::git(
            &self.remote,
            &[
                "rev-parse",
                "--verify",
                "-q",
                &format!("refs/heads/{branch}"),
            ],
        )
        .ok()
    }
}

/// Real git with the user's own settings kept out, and origin's URLs answered as set.
#[derive(Default)]
struct FakeGit {
    remote_url: Option<String>,
}

impl Git for FakeGit {
    fn git(&self, dir: &Path, args: &[&str]) -> Result<String, String> {
        if args == ["remote", "get-url", "origin"]
            || args == ["remote", "get-url", "--push", "--all", "origin"]
        {
            return Ok(self
                .remote_url
                .clone()
                .unwrap_or_else(|| "https://github.com/o/r.git".into()));
        }
        fixture::git(dir, args)
    }
}

/// How many calls of `host` start with `what`.
fn host_calls(host: &FakeHost, what: &str) -> usize {
    host.calls().iter().filter(|c| c.starts_with(what)).count()
}

/// The reports sent to the run, with the run they were for; `fail` makes the server unreachable.
#[derive(Default)]
struct FakeApi {
    updates: RefCell<Vec<(String, PrReport)>>,
    fail: std::cell::Cell<bool>,
}

impl RunReporter for FakeApi {
    fn report(&self, id: &str, report: &PrReport) -> Result<(), String> {
        if self.fail.get() {
            return Err("the server is not reachable".into());
        }
        self.updates.borrow_mut().push((id.into(), report.clone()));
        Ok(())
    }
}

fn opened_report() -> (String, PrReport) {
    (
        "100".to_string(),
        PrReport::Opened {
            pull_request: URL.into(),
            answers: Vec::new(),
        },
    )
}

fn run_of(project: &Project) -> PrRun {
    PrRun {
        id: "100".into(),
        worktree: Some(project.wt.display().to_string()),
        branch: Some("feature".into()),
        status: "running".into(),
        base_commit: None,
        pr_state: None,
        pr: None,
        unanswered: Vec::new(),
        pr_merged_early: false,
    }
}

fn options(project: &Project) -> Options {
    let body = project.wt.parent().unwrap().join("body.md");
    fs::write(&body, "Body text").unwrap();
    Options {
        title: "Add the thing".into(),
        body_file: body,
        base: Some("develop".into()),
        json: false,
    }
}

const URL: &str = "https://github.com/o/r/pull/7";

#[test]
fn a_new_pull_request_is_pushed_opened_and_recorded() {
    let project = Project::new();
    let host = FakeHost::opening(URL);
    let api = FakeApi::default();
    let opened = open(
        &run_of(&project),
        &options(&project),
        &host,
        &FakeGit::default(),
        &api,
    )
    .unwrap();

    assert_eq!(opened.pull_request, URL);
    assert!(opened.created);
    assert_eq!(
        (opened.branch.as_str(), opened.base.as_str()),
        ("feature", "develop")
    );
    // The branch is on the remote, at the commit that was reported.
    assert_eq!(
        project.remote_branch("feature"),
        Some(opened.commit.clone())
    );
    // The host was asked for the pull request against the base, with the title.
    assert_eq!(
        host.calls(),
        [
            "find_open feature",
            "check_new feature",
            "create feature into develop: Add the thing"
        ]
    );
    // The run records it, keeping its stage.
    assert_eq!(*api.updates.borrow(), [opened_report()]);
}

#[test]
fn a_retry_finds_the_open_pull_request_replaces_its_description_and_does_not_make_a_second() {
    let project = Project::new();
    let host = FakeHost::with_open(OpenPr {
        url: URL.into(),
        base: Some("release".into()),
    });
    let api = FakeApi::default();
    let opened = open(
        &run_of(&project),
        &options(&project),
        &host,
        &FakeGit::default(),
        &api,
    )
    .unwrap();
    assert_eq!(opened.pull_request, URL);
    assert!(!opened.created);
    assert_eq!(opened.base, "release", "the base of the open pull request");
    assert_eq!(host_calls(&host, "create"), 0);
    // Its description is replaced; the title is never sent.
    assert_eq!(
        host.calls(),
        [
            "find_open feature",
            "check_body",
            &format!("update_body {URL}")
        ]
    );
    assert!(render(&opened, &run_of(&project)).starts_with(&format!(
        "Pull request already open, description updated: {URL}"
    )),);
    // New commits still reach the pull request, and the run records it again.
    assert!(project.remote_branch("feature").is_some());
    assert_eq!(*api.updates.borrow(), [opened_report()]);
}

#[test]
fn a_run_that_records_its_pull_request_updates_only_that_one() {
    // The listed pull request is the recorded one, spelled differently, on GitHub and Azure Repos.
    let azure = "https://dev.azure.com/org/Proj/_git/repo/pullrequest/17";
    for (remote, recorded, listed) in [
        (
            "https://github.com/o/r.git",
            "https://github.com/O/r/pull/7/",
            URL,
        ),
        (
            "https://dev.azure.com/org/Proj/_git/repo",
            "https://org.visualstudio.com/Proj/_git/repo/pullrequest/17",
            azure,
        ),
    ] {
        let project = Project::new();
        let mut run = run_of(&project);
        run.pr = Some(recorded.into());
        let host = FakeHost::with_open(OpenPr {
            url: listed.into(),
            base: Some("develop".into()),
        });
        let git = FakeGit {
            remote_url: Some(remote.into()),
        };
        let opened = open(&run, &options(&project), &host, &git, &FakeApi::default()).unwrap();
        assert_eq!(opened.pull_request, listed);
        assert_eq!(
            host.calls(),
            [
                "find_open feature",
                "check_body",
                &format!("update_body {listed}")
            ]
        );
    }

    // The host lists another open pull request for the branch: the recorded one is updated, never the other.
    let project = Project::new();
    let mut run = run_of(&project);
    run.pr = Some(URL.into());
    let host = FakeHost::states(&[PrState::Open])
        .listing(OpenPr {
            url: "https://github.com/o/r/pull/8".into(),
            base: Some("develop".into()),
        })
        .recording("release", true);
    let opened = open(
        &run,
        &options(&project),
        &host,
        &FakeGit::default(),
        &FakeApi::default(),
    )
    .unwrap();
    assert_eq!((opened.pull_request.as_str(), opened.created), (URL, false));
    assert_eq!(
        opened.base, "release",
        "the base of the recorded pull request"
    );
    assert_eq!(
        host.calls(),
        [
            "find_open feature",
            &format!("recorded {URL}"),
            "check_body",
            &format!("update_body {URL}")
        ]
    );
}

#[test]
fn a_recorded_forgejo_pull_request_gets_the_push_and_keeps_its_description() {
    let project = Project::new();
    let url = "https://codeberg.org/acme/platform/pulls/7";
    let mut run = run_of(&project);
    run.pr = Some(url.into());
    let host = FakeHost::states(&[PrState::Open]).recording("develop", true);
    let git = FakeGit {
        remote_url: Some("https://codeberg.org/acme/platform.git".into()),
    };
    let opened = open(&run, &options(&project), &host, &git, &FakeApi::default()).unwrap();
    assert_eq!((opened.pull_request.as_str(), opened.created), (url, false));
    assert!(opened.description_kept);
    assert_eq!(
        project.remote_branch("feature"),
        Some(opened.commit.clone())
    );
    assert_eq!(
        host.calls(),
        [
            "find_open feature",
            &format!("recorded {url}"),
            "check_body"
        ],
        "the description is not replaced"
    );
    assert!(render(&opened, &run).starts_with("Pull request already open, branch pushed"));
    let note = warnings(&opened);
    assert!(
        note.starts_with("Note: Forgejo pull request descriptions are not refreshed"),
        "{note}"
    );
}

#[test]
fn a_recorded_pull_request_that_is_no_longer_open_stops_before_the_push() {
    for (state, listed) in [
        (PrState::Closed, None),
        (
            PrState::Merged,
            Some(OpenPr {
                url: "https://github.com/o/r/pull/8".into(),
                base: None,
            }),
        ),
    ] {
        let project = Project::new();
        let mut run = run_of(&project);
        run.pr = Some(URL.into());
        let mut host = FakeHost::states(&[state]);
        if let Some(listed) = listed {
            host = host.listing(listed);
        }
        let problem = open(
            &run,
            &options(&project),
            &host,
            &FakeGit::default(),
            &FakeApi::default(),
        )
        .unwrap_err();
        assert!(
            problem
                .0
                .contains(&format!("records the pull request at {URL}"))
                && problem.0.contains(&format!("is {}", state.label()))
                && problem.0.contains("nothing was pushed")
                && problem.0.contains("--clear-pr"),
            "{}",
            problem.0
        );
        assert_eq!(project.remote_branch("feature"), None);
        assert_eq!(host_calls(&host, "create") + host_calls(&host, "update"), 0);
    }
}

#[test]
fn a_recorded_pull_request_from_a_fork_stops_before_the_push() {
    // Open, from a branch of the same name, but in another repository than origin, where the push goes.
    let project = Project::new();
    let mut run = run_of(&project);
    run.pr = Some(URL.into());
    let host = FakeHost::states(&[PrState::Open]).recording("develop", false);
    let problem = open(
        &run,
        &options(&project),
        &host,
        &FakeGit::default(),
        &FakeApi::default(),
    )
    .unwrap_err();
    assert!(
        problem
            .0
            .contains("comes from another repository than origin")
            && problem.0.contains("nothing was pushed"),
        "{}",
        problem.0
    );
    assert_eq!(project.remote_branch("feature"), None);
    assert_eq!(host_calls(&host, "create") + host_calls(&host, "update"), 0);
}

#[test]
fn nothing_is_pushed_when_a_check_fails_first() {
    // Uncommitted changes, one of the Workspace checks `pr sync` shares (tested in `pr::sync`).
    let project = Project::new();
    fs::write(project.wt.join("work.txt"), "unsaved").unwrap();
    let problem = open(
        &run_of(&project),
        &options(&project),
        &FakeHost::opening(URL),
        &FakeGit::default(),
        &FakeApi::default(),
    )
    .unwrap_err();
    assert!(problem.0.contains("uncommitted"), "{}", problem.0);
    assert_eq!(project.remote_branch("feature"), None);

    // No commits beyond the base.
    let project = Project::new();
    run_git(&project.wt, &["reset", "-q", "--hard", "origin/develop"]);
    let problem = open(
        &run_of(&project),
        &options(&project),
        &FakeHost::opening(URL),
        &FakeGit::default(),
        &FakeApi::default(),
    )
    .unwrap_err();
    assert!(problem.0.contains("no commits beyond"), "{}", problem.0);
    assert_eq!(project.remote_branch("feature"), None);
}

#[test]
fn a_rejected_push_says_to_merge_and_never_forces() {
    let project = Project::new();
    // The remote already has a different commit on the branch.
    let other = project.wt.parent().unwrap().join("other");
    run_git(
        project.wt.parent().unwrap(),
        &[
            "clone",
            "-q",
            project.remote.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    run_git(
        &other,
        &["checkout", "-q", "-b", "feature", "origin/develop"],
    );
    run_git(
        &other,
        &["commit", "-q", "--allow-empty", "-m", "someone else"],
    );
    run_git(&other, &["push", "-q", "origin", "feature"]);
    let theirs = project.remote_branch("feature").unwrap();

    let host = FakeHost::opening(URL);
    let problem = open(
        &run_of(&project),
        &options(&project),
        &host,
        &FakeGit::default(),
        &FakeApi::default(),
    )
    .unwrap_err();
    assert!(
        problem.0.contains("rejected") && problem.0.contains("never a force-push"),
        "{}",
        problem.0
    );
    assert_eq!(
        project.remote_branch("feature"),
        Some(theirs),
        "the remote branch is untouched"
    );
    assert_eq!(host_calls(&host, "create"), 0);
}

#[test]
fn a_failed_creation_or_a_failed_record_says_what_happened_and_a_retry_is_safe() {
    let project = Project::new();
    // Nothing is open before the creation, and still nothing is open after it failed.
    let host = FakeHost::failing_create("`gh pr create` failed: GraphQL: Something went wrong");
    let problem = open(
        &run_of(&project),
        &options(&project),
        &host,
        &FakeGit::default(),
        &FakeApi::default(),
    )
    .unwrap_err();
    assert!(problem.0.contains("Something went wrong"), "{}", problem.0);
    assert_eq!(host_calls(&host, "find_open"), 2, "it looked again");

    // The pull request opened but the server did not take the record: the message names the URL.
    let api = FakeApi::default();
    api.fail.set(true);
    let problem = open(
        &run_of(&project),
        &options(&project),
        &FakeHost::opening(URL),
        &FakeGit::default(),
        &api,
    )
    .unwrap_err();
    assert!(
        problem.0.contains(URL)
            && problem.0.contains("run could not be updated")
            && problem.0.contains("Run the command again"),
        "{}",
        problem.0
    );
    // The retry it asks for finds that pull request, opens no second one and records it.
    let host = FakeHost::with_open(OpenPr {
        url: URL.into(),
        base: Some("develop".into()),
    });
    let api = FakeApi::default();
    let opened = open(
        &run_of(&project),
        &options(&project),
        &host,
        &FakeGit::default(),
        &api,
    )
    .unwrap();
    assert!(!opened.created && opened.recorded);
    assert_eq!(host_calls(&host, "create"), 0);
    assert_eq!(*api.updates.borrow(), [opened_report()]);

    // A run that is not running is not updated, and the pull request is still reported.
    let mut run = run_of(&project);
    run.status = "done".into();
    let api = FakeApi::default();
    open(
        &run,
        &options(&project),
        &FakeHost::opening(URL),
        &FakeGit::default(),
        &api,
    )
    .unwrap();
    assert!(api.updates.borrow().is_empty());
}

// --- rework 1 ---------------------------------------------------------------------------------------

#[test]
fn an_azure_origin_opens_through_the_host_and_pushes() {
    let project = Project::new();
    let url = "https://dev.azure.com/dutchworkz/Projects/_git/Kahoot/pullrequest/17";
    let git = FakeGit {
        remote_url: Some("https://dev.azure.com/dutchworkz/Projects/_git/Kahoot".into()),
    };
    let opened = open(
        &run_of(&project),
        &options(&project),
        &FakeHost::opening(url),
        &git,
        &FakeApi::default(),
    )
    .unwrap();
    assert_eq!(opened.pull_request, url);
    assert!(opened.created);
    assert_eq!(project.remote_branch("feature"), Some(opened.commit));
}

#[test]
fn a_failed_push_login_shows_the_credential_helper_lines_before_fatal() {
    let error = "You must install or update .NET to run this application.\nfatal: could not read Username for 'https://github.com': terminal prompts disabled\n";
    let origin = Origin {
        url: "https://github.com/o/r.git".into(),
        host: Host::GitHub,
    };
    let problem = push_problem(&origin, "feature", error);
    assert!(
        problem.0.contains("You must install or update .NET"),
        "{}",
        problem.0
    );
    assert!(
        problem.0.contains("terminal prompts disabled"),
        "{}",
        problem.0
    );
    assert!(problem.0.contains("credential.helper"), "{}", problem.0);
}

/// The review comment link of Finding `F<id>` on the pull request at `URL`.
fn comment_link(id: u32) -> String {
    format!("{URL}#discussion_r{id}")
}

/// A running run that records the pull request at `URL`, with fixed review Findings: F1 fixed in the pushed
/// commit, F2 in a commit the branch does not have.
fn reworked_run(project: &Project) -> PrRun {
    let head = fixture::git(&project.wt, &["rev-parse", "HEAD"]).unwrap();
    let mut run = run_of(project);
    run.pr = Some(URL.into());
    run.unanswered = vec![
        UnansweredComment {
            finding: "F1".into(),
            text: "Rename the\nflag".into(),
            fix_commit: head,
            url: comment_link(1),
            replied: false,
        },
        UnansweredComment {
            finding: "F2".into(),
            text: "Not pushed".into(),
            fix_commit: "0123456789abcdef0123456789abcdef01234567".into(),
            url: comment_link(2),
            replied: false,
        },
    ];
    run
}

fn listed_host() -> FakeHost {
    FakeHost::with_open(OpenPr {
        url: URL.into(),
        base: Some("develop".into()),
    })
}

/// The single pull request report sent for run 100, with the review `answers`.
fn answered_report(answers: Vec<ReviewAnswer>) -> [(String, PrReport); 1] {
    [(
        "100".to_string(),
        PrReport::Opened {
            pull_request: URL.into(),
            answers,
        },
    )]
}

#[test]
fn a_fixed_review_comment_is_answered_after_the_push_and_the_answer_recorded() {
    let project = Project::new();
    let run = reworked_run(&project);
    let host = listed_host();
    let api = FakeApi::default();
    let opened = open(&run, &options(&project), &host, &FakeGit::default(), &api).unwrap();

    let short: String = opened.commit.chars().take(7).collect();
    // The answer comes after the push and the new description; F2's fix is not in the pushed head.
    assert_eq!(
        project.remote_branch("feature"),
        Some(opened.commit.clone())
    );
    assert_eq!(
        host.calls(),
        [
            "find_open feature".to_string(),
            "check_body".into(),
            format!("update_body {URL}"),
            format!(
                "reply {}: Fixed in {short}: `Rename the flag`",
                comment_link(1)
            ),
            format!("resolve {}", comment_link(1)),
        ]
    );
    assert_eq!(
        opened.review_replies,
        [ReviewReply {
            finding: "F1".into(),
            review_comment: comment_link(1),
            replied: true,
            answered: true,
            error: None,
        }]
    );
    assert_eq!(
        *api.updates.borrow(),
        answered_report(vec![ReviewAnswer {
            id: "F1".into(),
            replied: true,
            error: None,
        }])
    );
    assert!(render(&opened, &run).contains(&format!(
        "Answered the review comment of F1: {}",
        comment_link(1)
    )));
    assert_eq!(warnings(&opened), "");
}

#[test]
fn a_failed_reply_is_a_warning_and_recorded_without_failing_the_command() {
    let project = Project::new();
    let run = reworked_run(&project);
    let host = listed_host().failing_replies("GitHub was down.");
    let api = FakeApi::default();
    let opened = open(&run, &options(&project), &host, &FakeGit::default(), &api).unwrap();

    assert_eq!(opened.review_replies.len(), 1);
    assert!(!opened.review_replies[0].answered);
    assert_eq!(
        host_calls(&host, "resolve"),
        0,
        "a failed reply resolves nothing"
    );
    assert_eq!(
        *api.updates.borrow(),
        answered_report(vec![ReviewAnswer {
            id: "F1".into(),
            replied: false,
            error: Some("GitHub was down.".into()),
        }])
    );
    assert_eq!(
        warnings(&opened),
        format!(
            "Warning: the review comment of F1 ({}) was not answered: GitHub was down. Run `jidoka pr open` again to retry.\n",
            comment_link(1)
        )
    );
}

#[test]
fn a_reply_whose_resolve_failed_is_recorded_and_not_posted_again() {
    let project = Project::new();
    let mut run = reworked_run(&project);
    let host = listed_host().failing_resolves("GitHub was down.");
    let api = FakeApi::default();
    let opened = open(&run, &options(&project), &host, &FakeGit::default(), &api).unwrap();
    assert_eq!(
        *api.updates.borrow(),
        answered_report(vec![ReviewAnswer {
            id: "F1".into(),
            replied: true,
            error: Some("GitHub was down.".into()),
        }])
    );
    assert!(!opened.review_replies[0].answered);

    // The next `pr open` finds the reply recorded and only resolves the comment.
    run.unanswered[0].replied = true;
    let host = listed_host();
    let api = FakeApi::default();
    let opened = open(&run, &options(&project), &host, &FakeGit::default(), &api).unwrap();
    assert_eq!(host_calls(&host, "reply"), 0);
    assert_eq!(
        host_calls(&host, &format!("resolve {}", comment_link(1))),
        1
    );
    assert!(opened.review_replies[0].answered);
}

#[test]
fn one_call_answers_at_most_one_update_of_review_comments_and_leaves_the_rest_for_the_next() {
    let project = Project::new();
    let mut run = reworked_run(&project);
    let fixed = run.unanswered[0].clone();
    run.unanswered = (1..=MAX_ANSWERS_PER_UPDATE + 1)
        .map(|id| UnansweredComment {
            finding: format!("F{id}"),
            url: comment_link(u32::try_from(id).unwrap()),
            ..fixed.clone()
        })
        .collect();
    let host = listed_host();
    let api = FakeApi::default();
    let opened = open(&run, &options(&project), &host, &FakeGit::default(), &api).unwrap();

    // Every reply posted is in the one update, which the run accepts.
    assert_eq!(host_calls(&host, "reply"), MAX_ANSWERS_PER_UPDATE);
    let updates = api.updates.borrow();
    let [(_, PrReport::Opened { answers, .. })] = updates.as_slice() else {
        panic!("one pull request report: {updates:?}");
    };
    assert_eq!(answers.len(), MAX_ANSWERS_PER_UPDATE);
    assert_eq!(opened.review_replies_waiting, 1);
    assert!(
        warnings(&opened).contains("1 more fixed review comments were not answered"),
        "{}",
        warnings(&opened)
    );
}

#[test]
fn a_run_that_is_not_running_answers_no_review_comment_and_says_why() {
    let project = Project::new();
    let mut run = reworked_run(&project);
    run.status = "blocked".into();
    let host = listed_host();
    let api = FakeApi::default();
    let opened = open(&run, &options(&project), &host, &FakeGit::default(), &api).unwrap();
    assert_eq!(host_calls(&host, "reply"), 0);
    assert_eq!(host_calls(&host, "resolve"), 0);
    assert!(api.updates.borrow().is_empty());
    // Only F1's fix is pushed, so only it is named.
    assert_eq!(opened.review_replies.len(), 1);
    let warning = warnings(&opened);
    assert!(
        warning.contains("review comment of F1")
            && warning.contains("not answered: run 100 is blocked")
            && warning.contains("Resume it"),
        "{warning}"
    );

    // A done run cannot be resumed, so the user is told to answer the comment by hand instead.
    run.status = "done".into();
    let opened = open(&run, &options(&project), &host, &FakeGit::default(), &api).unwrap();
    assert_eq!(host_calls(&host, "reply"), 0);
    let warning = warnings(&opened);
    assert!(
        warning.contains("run 100 is done")
            && warning.contains("yourself")
            && !warning.contains("Resume it"),
        "{warning}"
    );
}

#[test]
fn the_finding_text_in_a_reply_is_a_code_span_so_mentions_and_commands_do_nothing() {
    let comment = |text: &str| UnansweredComment {
        finding: "F1".into(),
        text: text.into(),
        fix_commit: "abc1234def".into(),
        url: comment_link(1),
        replied: false,
    };
    assert_eq!(
        reply_to(&comment("Ping @org/team and run /deploy")),
        "Fixed in abc1234: `Ping @org/team and run /deploy`"
    );
    // Backticks in the text never close the span early.
    assert_eq!(
        reply_to(&comment("Use `x` or ``y`` here")),
        "Fixed in abc1234: ```Use `x` or ``y`` here```"
    );
    assert_eq!(
        reply_to(&comment("`flag`")),
        "Fixed in abc1234: `` `flag` ``"
    );
}

#[test]
fn a_pull_request_that_merged_during_a_rework_is_replaced_by_a_follow_up() {
    let project = Project::new();
    let mut run = run_of(&project);
    run.pr = Some("https://github.com/o/r/pull/6".into());
    run.pr_merged_early = true;
    let host = FakeHost::opening(URL);
    let api = FakeApi::default();
    let opened = open(&run, &options(&project), &host, &FakeGit::default(), &api).unwrap();

    assert_eq!(opened.pull_request, URL);
    assert!(opened.created);
    // The merged pull request is neither asked about nor updated; the run records the new one.
    assert_eq!(host_calls(&host, "recorded"), 0);
    assert_eq!(host_calls(&host, "update_body"), 0);
    assert_eq!(*api.updates.borrow(), [opened_report()]);
}
