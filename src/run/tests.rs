use super::stage_exit::ReworkFindings;
use super::*;
use crate::test_support::{TestDir, advance_to, force_advance, new_run};

#[test]
fn generic_updates_cannot_complete_finish_with_or_without_a_summary() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = new_run(&store, "task");
    advance_to(&store, &run.id, Stage::Finish);
    assert!(parse_update(&["done", "--summary", "finish=Completed"]).is_err());
    assert!(serde_json::from_str::<UpdateRun>(r#"{"status":"done"}"#).is_err());
    let after = store.get(&run.id).unwrap().unwrap();
    assert!(after.finished_at.is_none() && after.summaries.is_empty());
    assert!(after.completion.is_none());
}

#[test]
fn agent_homes_are_recorded_per_agent_and_the_latest_wins() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let home = |name: &str| dir.0.path().join(name).to_str().unwrap().to_owned();
    let created = store
        .create(NewRun {
            title: "task".into(),
            project: "/work".into(),
            repository: None,
            session: Some("11111111-aaaa".into()),
            agent_homes: BTreeMap::from([("claude".into(), home(".claude"))]),
            model_routing: None,
        })
        .unwrap();
    assert_eq!(created.agent_homes["claude"], home(".claude"));

    let codex = format!("codex={}", home(".codex"));
    let work = format!("claude={}", home(".claude-work"));
    let updated = store
        .update(
            &created.id,
            parse_update(&["--agent-home", &codex, "--agent-home", &work]).unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        updated.agent_homes,
        BTreeMap::from([
            ("claude".into(), home(".claude-work")),
            ("codex".into(), home(".codex")),
        ])
    );
    // A record without agent homes leaves the field out.
    let plain = new_run(&store, "plain");
    assert!(
        serde_json::to_value(&plain)
            .unwrap()
            .get("agent_homes")
            .is_none()
    );
}

#[test]
fn an_agent_home_must_be_a_known_agent_and_an_absolute_path_without_control_characters() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = new_run(&store, "task");
    let absolute = dir.0.path().to_str().unwrap().to_owned();
    // As the server receives it.
    let update = |agent: &str, home: String| -> UpdateRun {
        serde_json::from_value(serde_json::json!({"agent_homes": {agent: home}})).unwrap()
    };
    let rejected = [
        ("gemini", absolute.clone()),
        ("claude", "relative/home".to_owned()),
        (
            "claude",
            format!("{absolute}/{}", "a".repeat(MAX_PATH_BYTES)),
        ),
        ("claude", format!("{absolute}/a\u{7}b")),
    ];
    for (agent, home) in rejected {
        let error = store.update(&run.id, update(agent, home)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{agent}");
    }
    // The CLI refuses the same before sending.
    assert!(parse_update(&["--agent-home", "claude=relative/home"]).is_err());
    assert!(parse_update(&["--agent-home", "claude"]).is_err());
    let stored = store.get(&run.id).unwrap().unwrap();
    assert!(stored.agent_homes.is_empty());
    assert!(store.update(&run.id, update("copilot", absolute)).is_ok());
}

#[test]
fn update_never_changes_the_stage_and_rejects_a_stage_field() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = new_run(&store, "task");
    let updated = store
        .update(&run.id, parse_update(&["--activity", "x"]).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(updated.stage, Stage::Define);
    let rejected: Result<UpdateRun, _> =
        serde_json::from_str(r#"{"stage":"build","status":"running"}"#);
    assert!(rejected.is_err());
}

#[test]
fn recording_the_mode_reports_the_workflow_skill_and_observed_skills_are_stored_once() {
    use crate::usage::token_usage::UsedSkill;
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = new_run(&store, "task");
    let skills = |run: &Run| -> Vec<(String, Stage)> {
        run.run_reports
            .iter()
            .filter(|report| matches!(report.kind, ReportKind::Skill))
            .map(|report| (report.text.clone(), report.stage))
            .collect()
    };
    let mode = || parse_update(&["--mode", "jidoka-fast"]).unwrap();
    store.update(&run.id, mode()).unwrap();
    // Recording the mode again adds nothing.
    let after = store.update(&run.id, mode()).unwrap().unwrap();
    assert_eq!(skills(&after), vec![("jidoka-fast".into(), Stage::Define)]);

    let seen = |name: &str, stage| UsedSkill {
        stage,
        name: name.into(),
        at: 5,
    };
    let observed = [
        seen("jidoka-fast", Stage::Define),
        seen("rust", Stage::Build),
    ];
    store.observe_skills(&run.id, &observed).unwrap();
    store.observe_skills(&run.id, &observed).unwrap();
    let stored = store.get(&run.id).unwrap().unwrap();
    assert_eq!(
        skills(&stored),
        vec![
            ("jidoka-fast".into(), Stage::Define),
            ("rust".into(), Stage::Build)
        ]
    );
}

struct FixedGit;
impl crate::git::Git for FixedGit {
    fn git(&self, _: &Path, _: &[&str]) -> Result<String, String> {
        Ok("abc1234".into())
    }
}

/// A worktree git cannot read, to show a refusal comes before any git call.
struct BrokenGit;
impl crate::git::Git for BrokenGit {
    fn git(&self, _: &Path, _: &[&str]) -> Result<String, String> {
        Err("git cannot read the worktree".into())
    }
}

#[test]
fn findings_are_recorded_resolved_and_gate_the_rework() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = new_run(&store, "task");
    let id = run.id.as_str();
    let update = |options: &[&str]| {
        let parsed = parse_update(options).map_err(io_invalid)?;
        store.update_with(id, parsed, &FixedGit)
    };
    update(&["--mode", "jidoka-balanced", "--worktree", "/work/wt"]).unwrap();
    advance_to(&store, id, Stage::Check);

    update(&["--finding", "code-review", "-", "Bug"]).unwrap();
    let rework =
        |finding: String, classification, decision: Option<&str>| LifecycleRequest::Rework {
            findings: vec![ClassifiedFinding {
                id: finding,
                classification,
            }],
            decision: decision.map(str::to_owned),
            to: Stage::Build,
        };
    let start = || rework("F1".into(), FindingClassification::Behavior, None);
    assert!(
        store
            .transition_with(
                id,
                rework("F9".into(), FindingClassification::Behavior, None),
                &FixedGit,
            )
            .is_err()
    );
    let moved = store
        .transition_with(id, start(), &FixedGit)
        .unwrap()
        .unwrap();
    assert!(store.transition_with(id, start(), &FixedGit).is_err());
    assert_eq!(moved.stage, Stage::Build);
    assert_eq!(moved.findings[0].id, "F1");
    assert_eq!(moved.findings[0].rework, Some(1));
    assert_eq!(moved.findings[0].reviewed_commit, "abc1234");

    let fixed = update(&["--finding-status", "F1=fixed"]).unwrap().unwrap();
    assert_eq!(fixed.findings[0].fix_commit.as_deref(), Some("abc1234"));
    assert!(fixed.findings[0].resolved_at.is_some());
    assert_eq!(
        moved.rework_history[0].included,
        ReworkFindings::Classified {
            findings: vec![ClassifiedFinding {
                id: "F1".into(),
                classification: FindingClassification::Behavior
            }]
        }
    );
    for (count, finding, decision) in [
        (2, "F2", None),
        (3, "F3", Some("User approved the behavior fix")),
        (4, "F4", Some("User approved one more Rework")),
    ] {
        advance_to(&store, id, Stage::Check);
        update(&["--finding", "code-review", "-", "Another bug"]).unwrap();
        if decision.is_some() {
            let saved = std::fs::read(dir.0.path().join("runs.json")).unwrap();
            let error = store
                .transition_with(
                    id,
                    rework(finding.into(), FindingClassification::Behavior, None),
                    &FixedGit,
                )
                .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains(&format!("Rework {count} requires the user's decision")),
                "{error}"
            );
            assert_eq!(
                std::fs::read(dir.0.path().join("runs.json")).unwrap(),
                saved
            );
        }
        let moved = store
            .transition_with(
                id,
                rework(finding.into(), FindingClassification::Behavior, decision),
                &FixedGit,
            )
            .unwrap()
            .unwrap();
        assert_eq!((moved.stage, moved.rework), (Stage::Build, Some(count)));
        let recorded = moved.rework_history.last().unwrap();
        assert!(
            matches!(&recorded.included, ReworkFindings::Classified { findings } if findings[0].id == finding)
        );
        assert_eq!(recorded.decision.as_deref(), decision);
        update(&["--finding-status", &format!("{finding}=fixed")]).unwrap();
    }
}

#[test]
fn finish_records_findings_also_while_blocked_and_closes_them_without_fixed() {
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let run = new_run(&store, "task");
    let id = run.id.as_str();
    let update = |options: &[&str]| {
        let parsed = parse_update(options).map_err(io_invalid)?;
        store.update_with(id, parsed, &FixedGit)
    };
    update(&["--mode", "jidoka-full", "--worktree", "/work/wt"]).unwrap();
    advance_to(&store, id, Stage::Check);
    update(&["--finding", "code-review", "-", "Bug"]).unwrap();
    update(&["--finding-status", "F1=dismissed:not a bug"]).unwrap();
    advance_to(&store, id, Stage::Finish);

    let recorded = update(&["--finding", "review", "-", "Rename the flag"])
        .unwrap()
        .unwrap();
    let added = &recorded.findings[1];
    assert_eq!((added.id.as_str(), added.check.as_str()), ("F2", "review"));
    assert_eq!(added.reviewed_commit, "abc1234");
    assert_eq!(added.state, FindingState::Open);

    store
        .transition(
            id,
            parse_lifecycle("block", &["--reason", "CI timed out"]).unwrap(),
        )
        .unwrap();
    let blocked = update(&["--finding", "user", "src/a.rs:3", "Also log it"])
        .unwrap()
        .unwrap();
    assert_eq!(blocked.status, RunStatus::Blocked);
    assert_eq!(blocked.findings[2].id, "F3");

    let saved = std::fs::read(&path).unwrap();
    let error = update(&["--finding-status", "F2=fixed"]).unwrap_err();
    assert!(
        error.to_string().contains("fixes come from a Rework"),
        "{error}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), saved);

    let closed = update(&[
        "--finding-status",
        "F2=dismissed:reviewer agreed",
        "--finding-status",
        "F3=deferred:user chose to finish",
    ])
    .unwrap()
    .unwrap();
    let states: Vec<_> = closed.findings.iter().map(|f| f.state).collect();
    assert_eq!(
        states,
        [
            FindingState::Dismissed,
            FindingState::Dismissed,
            FindingState::Deferred
        ]
    );
}

/// The pull request of the run `finish_with_pull_request` starts, and a review comment on it.
const RUN_PR: &str = "https://github.com/o/r/pull/7";
const RUN_PR_COMMENT: &str = "https://github.com/o/r/pull/7#discussion_r11";

/// A Full run in Finish with `RUN_PR` recorded, and the review Finding of `RUN_PR_COMMENT` as F1.
fn finish_with_pull_request(store: &RunStore) -> String {
    let id = new_run(store, "task").id;
    let setup = parse_update(&[
        "--mode",
        "jidoka-full",
        "--worktree",
        "/work/wt",
        "--pr",
        RUN_PR,
    ]);
    store.update_with(&id, setup.unwrap(), &FixedGit).unwrap();
    advance_to(store, &id, Stage::Finish);
    let finding = parse_update(&[
        "--finding",
        "review",
        "-",
        "Rename it",
        "--review-comment",
        RUN_PR_COMMENT,
    ]);
    store.update_with(&id, finding.unwrap(), &FixedGit).unwrap();
    id
}

#[test]
fn a_review_comment_is_recorded_once_whatever_its_spelling() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let id = finish_with_pull_request(&store);
    let run = store.get(&id).unwrap().unwrap();
    let recorded = run.findings[0].review_comment.as_ref().unwrap();
    assert_eq!(
        (
            recorded.url.as_str(),
            recorded.answered_at,
            &recorded.answer_error
        ),
        (RUN_PR_COMMENT, None, &None)
    );

    let update = parse_update(&[
        "--finding",
        "review",
        "a.rs:1",
        "Same comment, other words",
        "--review-comment",
        "http://GitHub.com/o/r/pull/7/files#discussion_r11",
        "--finding",
        "user",
        "-",
        "Also log it",
    ]);
    let (run, notes) = store
        .update_noting(&id, update.unwrap(), &FixedGit)
        .unwrap()
        .unwrap();
    let ids: Vec<_> = run.findings.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids, ["F1", "F2"]);
    assert_eq!(run.findings[1].check, "user");
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0].starts_with("F1 already records review comment"),
        "{notes:?}"
    );
}

#[test]
fn a_review_comment_that_does_not_fit_is_refused_and_changes_nothing() {
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let id = finish_with_pull_request(&store);
    let saved = std::fs::read(&path).unwrap();
    let finding = |check: &'static str, link: &'static str| {
        vec!["--finding", check, "-", "Bug", "--review-comment", link]
    };
    for (options, expected) in [
        (
            finding("code-review", RUN_PR_COMMENT),
            "only for a Finding of check review",
        ),
        (finding("review", RUN_PR), "#pullrequestreview-<id>"),
        (
            finding("review", "https://github.com/o/r/pull/8#discussion_r1"),
            "another pull request",
        ),
        (
            vec!["--activity", "x", "--review-comment", RUN_PR_COMMENT],
            "belongs to the --finding right before it",
        ),
    ] {
        let error = parse_update(&options)
            .map_err(io_invalid)
            .and_then(|update| store.update_with(&id, update, &FixedGit))
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{options:?}: {error}");
        assert_eq!(std::fs::read(&path).unwrap(), saved);
    }
}

#[test]
fn fast_finish_takes_a_finding_and_a_rework_back_to_build_only() {
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let run = new_run(&store, "task");
    let id = run.id.as_str();
    let update = |options: &[&str]| {
        let parsed = parse_update(options).map_err(io_invalid)?;
        store.update_with(id, parsed, &FixedGit)
    };
    update(&["--mode", "jidoka-fast", "--worktree", "/work/wt"]).unwrap();
    advance_to(&store, id, Stage::Finish);
    let recorded = update(&["--finding", "user", "-", "Rename the flag"])
        .unwrap()
        .unwrap();
    assert_eq!(recorded.findings[0].id, "F1");
    assert_eq!(recorded.findings[0].state, FindingState::Open);

    let saved = std::fs::read(&path).unwrap();
    let to_define = parse_lifecycle(
        "rework",
        &[
            "--to",
            "define",
            "--finding",
            "F1=behavior",
            "--decision",
            "User asked",
        ],
    )
    .unwrap();
    let error = store.transition_with(id, to_define, &FixedGit).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("a jidoka-fast Rework returns to build only, not define"),
        "{error}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), saved);

    let request = parse_lifecycle("rework", &["--finding", "F1=wording"]).unwrap();
    let moved = store
        .transition_with(id, request, &FixedGit)
        .unwrap()
        .unwrap();
    assert_eq!((moved.stage, moved.rework), (Stage::Build, Some(1)));
    let record = &moved.rework_history[0];
    assert_eq!((record.from, record.to), (Stage::Finish, Stage::Build));
    assert_eq!(moved.findings[0].rework, Some(1));
}

#[test]
fn a_done_run_refuses_open_findings_but_takes_closing_outcomes_and_other_updates() {
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let run = new_run(&store, "task");
    let id = run.id.as_str();
    let update = |options: &[&str]| {
        let parsed = parse_update(options).map_err(io_invalid)?;
        store.update_with(id, parsed, &FixedGit)
    };
    update(&[
        "--mode",
        "jidoka-full",
        "--worktree",
        "/work/wt",
        "--summary",
        "finish=Merged",
    ])
    .unwrap();
    advance_to(&store, id, Stage::Finish);
    update(&["--finding", "review", "-", "Rename the flag"]).unwrap();
    update(&["--finding", "user", "-", "Also log it"]).unwrap();
    update(&["--finding-status", "F2=deferred:later"]).unwrap();
    let done = force_advance(&store, id, None);
    assert_eq!(done.status, RunStatus::Done);

    let saved = std::fs::read(&path).unwrap();
    for (options, expected) in [
        (
            ["--finding", "review", "-", "Late comment"].as_slice(),
            "it has no pull request, so it can no longer start a Rework",
        ),
        (
            &["--finding-status", "F2=open"],
            "a done run reopens no Findings",
        ),
    ] {
        let error = update(options).unwrap_err();
        assert!(error.to_string().contains(expected), "{options:?}: {error}");
        assert_eq!(std::fs::read(&path).unwrap(), saved);
    }
    let closed = update(&[
        "--finding-status",
        "F1=deferred:merged without it",
        "--activity",
        "Worktree cleaned up",
    ])
    .unwrap()
    .unwrap();
    assert_eq!(closed.findings[0].state, FindingState::Deferred);
    assert_eq!(closed.activity.as_deref(), Some("Worktree cleaned up"));
}

/// A run in `mode` with `pr` recorded, if any, that an override completed in Finish.
fn done_in_finish(store: &RunStore, mode: &str, pr: Option<&str>) -> String {
    let id = new_run(store, "task").id;
    let mut setup = vec![
        "--mode",
        mode,
        "--worktree",
        "/work/wt",
        "--summary",
        "finish=Opened it",
    ];
    setup.extend(pr.map(|url| ["--pr", url]).into_iter().flatten());
    store
        .update_with(&id, parse_update(&setup).unwrap(), &FixedGit)
        .unwrap();
    advance_to(store, &id, Stage::Finish);
    assert_eq!(force_advance(store, &id, None).status, RunStatus::Done);
    id
}

#[test]
fn a_done_run_with_an_open_pull_request_takes_a_review_finding_and_a_rework() {
    for (to, options) in [
        (Stage::Build, ["--finding", "F2=wording"].as_slice()),
        (
            Stage::Define,
            &[
                "--to",
                "define",
                "--finding",
                "F2=behavior",
                "--decision",
                "User asked",
            ],
        ),
    ] {
        let dir = TestDir::new();
        let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
        let id = new_run(&store, "task").id;
        let update = |options: &[&str]| {
            let parsed = parse_update(options).map_err(io_invalid)?;
            store.update_with(&id, parsed, &FixedGit)
        };
        let setup = [
            "--mode",
            "jidoka-balanced",
            "--worktree",
            "/work/wt",
            "--pr",
            RUN_PR,
        ];
        update(&[setup.as_slice(), &["--summary", "finish=Opened it"]].concat()).unwrap();
        // A Rework from Check first, so the one from done shows the shared count.
        advance_to(&store, &id, Stage::Check);
        update(&["--finding", "code-review", "-", "Typo"]).unwrap();
        let first = parse_lifecycle("rework", &["--finding", "F1=wording"]).unwrap();
        store.transition_with(&id, first, &FixedGit).unwrap();
        update(&["--finding-status", "F1=fixed"]).unwrap();
        advance_to(&store, &id, Stage::Finish);
        let finished_at = force_advance(&store, &id, None).finished_at.unwrap();

        let error = update(&["--finding", "code-review", "-", "Late"]).unwrap_err();
        assert!(
            error.to_string().contains("only review and user Findings"),
            "{error}"
        );
        update(&[
            "--finding",
            "review",
            "-",
            "Rename it",
            "--review-comment",
            RUN_PR_COMMENT,
        ])
        .unwrap();
        let host = crate::pr::host::FakeHost::states(&[crate::pr::state::PrState::Open]);
        let request = parse_lifecycle("rework", options).unwrap();
        let reworked = store
            .transition_live(&id, request, &FixedGit, &host)
            .unwrap()
            .unwrap();

        assert_eq!(host.calls(), [format!("state {RUN_PR}")]);
        assert_eq!(
            (reworked.status, reworked.stage, reworked.rework),
            (RunStatus::Running, to, Some(2))
        );
        assert!(reworked.completion.is_none() && reworked.finished_at.is_none());
        let record = reworked.rework_history.last().unwrap();
        assert_eq!(
            (record.from, record.to, record.done_at),
            (Stage::Finish, to, Some(finished_at))
        );
        // The earlier exit to done stays.
        let exits: Vec<_> = reworked
            .stage_exits
            .iter()
            .rev()
            .take(2)
            .map(|e| e.to)
            .collect();
        assert_eq!(exits, [Some(to), None]);
    }
}

#[test]
fn a_done_fast_run_with_an_open_pull_request_takes_a_review_finding_and_a_rework_to_build() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let id = done_in_finish(&store, "jidoka-fast", Some(RUN_PR));
    let late = parse_update(&[
        "--finding",
        "review",
        "-",
        "Rename it",
        "--review-comment",
        RUN_PR_COMMENT,
    ]);
    store.update_with(&id, late.unwrap(), &FixedGit).unwrap();
    let host = crate::pr::host::FakeHost::states(&[crate::pr::state::PrState::Open]);
    let request = parse_lifecycle("rework", &["--finding", "F1=behavior"]).unwrap();
    let reworked = store
        .transition_live(&id, request, &FixedGit, &host)
        .unwrap()
        .unwrap();
    assert_eq!(
        (reworked.status, reworked.stage, reworked.rework),
        (RunStatus::Running, Stage::Build, Some(1))
    );
    assert!(reworked.completion.is_none());
}

#[test]
fn a_rework_from_done_is_refused_when_the_run_or_its_pull_request_cannot_take_it() {
    use crate::pr::{host::FakeHost, state::PrState};
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let record_late_finding = |id: &str| {
        let late = parse_update(&["--finding", "review", "-", "Rename it"]).unwrap();
        store.update_with(id, late, &FixedGit).unwrap();
    };
    let merged = {
        let id = new_run(&store, "task").id;
        let setup = parse_update(&[
            "--mode",
            "jidoka-fast",
            "--worktree",
            "/work/wt",
            "--pr",
            RUN_PR,
        ]);
        store.update_with(&id, setup.unwrap(), &FixedGit).unwrap();
        advance_to(&store, &id, Stage::Finish);
        store
            .advance(&id, AdvanceMetadata::default(), |_| {
                Ok(Exit::Merged { url: RUN_PR.into() })
            })
            .unwrap();
        id
    };
    let cleaned_up = done_in_finish(&store, "jidoka-fast", Some(RUN_PR));
    store
        .transition(
            &cleaned_up,
            LifecycleRequest::WorkspaceCleanedUp {
                worktree: Some("/work/wt".into()),
                branch: None,
            },
        )
        .unwrap();
    let open_pr = |mode| {
        let id = done_in_finish(&store, mode, Some(RUN_PR));
        record_late_finding(&id);
        id
    };
    let cases = [
        (
            merged,
            FakeHost::states(&[PrState::Open]),
            "its pull request merged",
        ),
        (
            cleaned_up,
            FakeHost::states(&[PrState::Open]),
            "its worktree was cleaned up",
        ),
        (
            done_in_finish(&store, "jidoka-full", None),
            FakeHost::states(&[PrState::Open]),
            "it has no pull request",
        ),
        (
            open_pr("jidoka-balanced"),
            FakeHost::states(&[PrState::Merged]),
            "its pull request is merged",
        ),
        (
            open_pr("jidoka-fast"),
            FakeHost::states(&[PrState::Merged]),
            "its pull request is merged",
        ),
        (
            open_pr("jidoka-fast"),
            FakeHost::states(&[PrState::Closed]),
            "its pull request is closed",
        ),
        (
            open_pr("jidoka-balanced"),
            FakeHost::new(vec![Err("gh: not signed in".into())]),
            "Could not read the pull request https://github.com/o/r/pull/7: gh: not signed in",
        ),
    ];
    for (id, host, expected) in cases {
        let saved = std::fs::read(&path).unwrap();
        let request = parse_lifecycle("rework", &["--finding", "F1=wording"]).unwrap();
        let error = store
            .transition_live(&id, request, &FixedGit, &host)
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{expected}: {error}");
        if !expected.starts_with("Could not read") {
            assert!(error.to_string().contains("start a new run"), "{error}");
        }
        assert_eq!(std::fs::read(&path).unwrap(), saved, "{expected}");
        let run = store.get(&id).unwrap().unwrap();
        assert_eq!(run.status, RunStatus::Done, "{expected}");
    }
}

#[test]
fn reworks_from_check_and_finish_share_the_count_and_the_decision_rule() {
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let run = new_run(&store, "task");
    let id = run.id.as_str();
    let update = |options: &[&str]| {
        store
            .update_with(id, parse_update(options).unwrap(), &FixedGit)
            .unwrap()
            .unwrap()
    };
    let rework = |options: &[&str]| {
        store.transition_with(id, parse_lifecycle("rework", options).unwrap(), &FixedGit)
    };
    update(&["--mode", "jidoka-full", "--worktree", "/work/wt"]);
    advance_to(&store, id, Stage::Check);
    update(&["--finding", "code-review", "-", "Typo"]);
    rework(&["--finding", "F1=wording"]).unwrap();
    update(&["--finding-status", "F1=fixed"]);
    advance_to(&store, id, Stage::Finish);
    update(&["--finding", "review", "-", "Rename the flag"]);
    let second = rework(&["--finding", "F2=wording"]).unwrap().unwrap();
    assert_eq!((second.stage, second.rework), (Stage::Build, Some(2)));
    update(&["--finding-status", "F2=fixed"]);
    advance_to(&store, id, Stage::Finish);
    update(&["--finding", "user", "-", "Also log it"]);

    let saved = std::fs::read(&path).unwrap();
    let undecided = rework(&["--finding", "F3=behavior"]).unwrap_err();
    assert!(
        undecided
            .to_string()
            .contains("Rework 3 requires the user's decision"),
        "{undecided}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), saved);
    store
        .transition(
            id,
            parse_lifecycle("block", &["--reason", "CI timed out"]).unwrap(),
        )
        .unwrap();
    let blocked_at = std::fs::read(&path).unwrap();
    let decided = [
        "--finding",
        "F3=behavior",
        "--decision",
        "User asked for it",
    ];
    let request = parse_lifecycle("rework", &decided).unwrap();
    let blocked = store.transition_with(id, request, &BrokenGit).unwrap_err();
    assert!(blocked.to_string().contains("resume it"), "{blocked}");
    assert_eq!(std::fs::read(&path).unwrap(), blocked_at);
    store
        .transition(
            id,
            parse_lifecycle("resume", &["--source", "User"]).unwrap(),
        )
        .unwrap();

    let third = rework(&decided).unwrap().unwrap();
    assert_eq!((third.stage, third.rework), (Stage::Build, Some(3)));
    let origins: Vec<_> = third.rework_history.iter().map(|r| r.from).collect();
    assert_eq!(origins, [Stage::Check, Stage::Finish, Stage::Finish]);
    assert_eq!(third.findings[2].rework, Some(3));
}

#[test]
fn a_rework_to_define_from_check_or_finish_needs_a_behavior_finding_and_a_decision() {
    for origin in [Stage::Check, Stage::Finish] {
        let dir = TestDir::new();
        let path = dir.0.path().join("runs.json");
        let store = RunStore::open(&path).unwrap();
        let run = new_run(&store, "task");
        let id = run.id.as_str();
        let update = |options: &[&str]| {
            store
                .update_with(id, parse_update(options).unwrap(), &FixedGit)
                .unwrap()
                .unwrap()
        };
        let rework = |options: &[&str]| {
            store.transition_with(id, parse_lifecycle("rework", options).unwrap(), &FixedGit)
        };
        update(&[
            "--mode",
            "jidoka-full",
            "--worktree",
            "/work/wt",
            "--spec",
            "https://example.com/1",
            "--ticket",
            "https://example.com/2 First",
        ]);
        advance_to(&store, id, origin);
        update(&["--finding", "user", "-", "Also cover the new case"]);

        let saved = std::fs::read(&path).unwrap();
        for (options, reason) in [
            (
                [
                    "--to",
                    "define",
                    "--finding",
                    "F1=wording",
                    "--decision",
                    "Go",
                ]
                .as_slice(),
                "at least one Finding must be classified behavior",
            ),
            (
                &["--to", "define", "--finding", "F1=behavior"],
                "A Rework to define requires the user's decision",
            ),
        ] {
            let error = rework(options).unwrap_err();
            assert!(error.to_string().contains(reason), "{origin:?}: {error}");
            assert_eq!(std::fs::read(&path).unwrap(), saved);
        }

        let moved = rework(&[
            "--to",
            "define",
            "--finding",
            "F1=behavior",
            "--decision",
            "User changed the spec",
        ])
        .unwrap()
        .unwrap();
        assert_eq!((moved.stage, moved.rework), (Stage::Define, Some(1)));
        assert_eq!(moved.spec.as_deref(), Some("https://example.com/1"));
        assert_eq!(moved.tickets.len(), 1);
        let started = &moved.rework_history[0];
        assert_eq!(
            (started.from, started.to, started.head.as_deref()),
            (origin, Stage::Define, Some("abc1234"))
        );
        assert_eq!(moved.stage_exits.last().unwrap().to, Some(Stage::Define));
        let define = moved.timeline.last().unwrap();
        assert_eq!((define.stage, define.rework), (Stage::Define, Some(1)));
    }
}

#[test]
fn fast_refuses_a_rework_from_build() {
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let run = new_run(&store, "task");
    let id = run.id.as_str();
    store
        .update_with(
            id,
            parse_update(&["--mode", "jidoka-fast", "--worktree", "/work/wt"]).unwrap(),
            &FixedGit,
        )
        .unwrap();
    advance_to(&store, id, Stage::Build);
    let saved = std::fs::read(&path).unwrap();
    let request = parse_lifecycle("rework", &["--finding", "F1=behavior"]).unwrap();
    let error = store.transition_with(id, request, &BrokenGit).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Rework starts from check or finish"),
        "{error}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), saved);
}

#[test]
fn fast_reworks_share_the_cap_and_the_decision_rule() {
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let run = new_run(&store, "task");
    let id = run.id.as_str();
    let update = |options: &[&str]| {
        store
            .update_with(id, parse_update(options).unwrap(), &FixedGit)
            .unwrap()
            .unwrap()
    };
    let rework = |options: &[&str]| {
        store.transition_with(id, parse_lifecycle("rework", options).unwrap(), &FixedGit)
    };
    update(&["--mode", "jidoka-fast", "--worktree", "/work/wt"]);
    advance_to(&store, id, Stage::Finish);
    for count in 1..=2 {
        update(&["--finding", "review", "-", "Typo"]);
        let moved = rework(&["--finding", &format!("F{count}=behavior")])
            .unwrap()
            .unwrap();
        assert_eq!((moved.stage, moved.rework), (Stage::Build, Some(count)));
        update(&["--finding-status", &format!("F{count}=fixed")]);
        advance_to(&store, id, Stage::Finish);
    }
    update(&["--finding", "user", "-", "Also log it"]);
    let saved = std::fs::read(&path).unwrap();
    let undecided = rework(&["--finding", "F3=behavior"]).unwrap_err();
    assert!(
        undecided
            .to_string()
            .contains("Rework 3 requires the user's decision"),
        "{undecided}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), saved);
    let third = rework(&["--finding", "F3=wording"]).unwrap().unwrap();
    assert_eq!(third.rework, Some(3));
    update(&["--finding-status", "F3=fixed"]);
    advance_to(&store, id, Stage::Finish);

    update(&["--finding", "review", "-", "Typo"]);
    let fourth = rework(&["--finding", "F4=wording"]).unwrap_err();
    assert!(
        fourth
            .to_string()
            .contains("Rework 4 requires the user's decision"),
        "{fourth}"
    );
    let decided = rework(&["--finding", "F4=wording", "--decision", "User asked"]);
    assert_eq!(decided.unwrap().unwrap().rework, Some(4));
}

#[test]
fn a_rework_is_classified_by_every_open_finding_in_either_order() {
    for order in [["F1=wording", "F2=behavior"], ["F1=behavior", "F2=wording"]] {
        let dir = TestDir::new();
        let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
        let run = new_run(&store, "task");
        let id = run.id.as_str();
        let update = |options: &[&str]| {
            let parsed = parse_update(options).map_err(io_invalid)?;
            store.update_with(id, parsed, &FixedGit)
        };
        update(&["--mode", "jidoka-balanced", "--worktree", "/work/wt"]).unwrap();
        advance_to(&store, id, Stage::Check);
        update(&["--finding", "code-review", "-", "One"]).unwrap();
        update(&["--finding", "code-review", "-", "Two"]).unwrap();
        // Make this the third Rework so behavior needs the user's decision.
        for count in 1..=2 {
            let moved = store
                .transition_with(
                    id,
                    parse_lifecycle(
                        "rework",
                        &["--finding", "F1=wording", "--finding", "F2=wording"],
                    )
                    .unwrap(),
                    &FixedGit,
                )
                .unwrap()
                .unwrap();
            assert_eq!(moved.rework, Some(count));
            update(&[
                "--finding-status",
                "F1=fixed",
                "--finding-status",
                "F2=fixed",
            ])
            .unwrap();
            advance_to(&store, id, Stage::Check);
            update(&["--finding-status", "F1=open", "--finding-status", "F2=open"]).unwrap();
        }
        let saved = std::fs::read(dir.0.path().join("runs.json")).unwrap();
        let request = |extra: &[&str]| {
            let mut options = Vec::new();
            for finding in extra {
                options.extend(["--finding", finding]);
            }
            parse_lifecycle("rework", &options).unwrap()
        };
        // Missing, repeated, unknown and undecided requests change nothing.
        for (extra, wanted) in [
            (vec![order[0]], "Missing classifications"),
            (vec![order[0], order[0], order[1]], "more than once"),
            (vec![order[0], order[1], "F9=wording"], "not open"),
            (vec![order[0], order[1]], "requires the user's decision"),
        ] {
            let error = store
                .transition_with(id, request(&extra), &FixedGit)
                .unwrap_err();
            assert!(error.to_string().contains(wanted), "{error}");
            assert_eq!(
                std::fs::read(dir.0.path().join("runs.json")).unwrap(),
                saved
            );
        }
        let mut with_decision = request(&order);
        if let LifecycleRequest::Rework { decision, .. } = &mut with_decision {
            *decision = Some("User approved the behavior fix".into());
        }
        let moved = store
            .transition_with(id, with_decision, &FixedGit)
            .unwrap()
            .unwrap();
        assert_eq!((moved.stage, moved.rework), (Stage::Build, Some(3)));
        let recorded = moved.rework_history.last().unwrap();
        assert_eq!(recorded.classification, FindingClassification::Behavior);
        assert!(moved.findings.iter().all(|f| f.rework == Some(3)));
    }
}

#[test]
fn a_wording_only_rework_needs_a_decision_from_the_fourth() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = new_run(&store, "task");
    let id = run.id.as_str();
    let update = |options: &[&str]| {
        let parsed = parse_update(options).map_err(io_invalid)?;
        store.update_with(id, parsed, &FixedGit)
    };
    update(&["--mode", "jidoka-balanced", "--worktree", "/work/wt"]).unwrap();
    advance_to(&store, id, Stage::Check);
    for count in 1..=4 {
        update(&["--finding", "code-review", "-", "Typo"]).unwrap();
        let finding = format!("F{count}=wording");
        let request = parse_lifecycle("rework", &["--finding", &finding]).unwrap();
        if count == 4 {
            let saved = std::fs::read(dir.0.path().join("runs.json")).unwrap();
            let error = store.transition_with(id, request, &FixedGit).unwrap_err();
            assert!(
                error.to_string().contains("requires the user's decision"),
                "{error}"
            );
            assert_eq!(
                std::fs::read(dir.0.path().join("runs.json")).unwrap(),
                saved
            );
            break;
        }
        // Reworks 1 to 3 need no decision when every Finding is wording.
        let moved = store
            .transition_with(id, request, &FixedGit)
            .unwrap()
            .unwrap();
        assert_eq!((moved.stage, moved.rework), (Stage::Build, Some(count)));
        update(&["--finding-status", &format!("F{count}=fixed")]).unwrap();
        advance_to(&store, id, Stage::Check);
    }
}

#[test]
fn failed_updates_leave_the_store_unchanged() {
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let run = store
        .create(NewRun {
            title: "task".into(),
            project: "/work".into(),
            repository: None,
            session: None,
            agent_homes: Default::default(),
            model_routing: None,
        })
        .unwrap();
    let apply = |stage, args: &[&str]| {
        advance_to(&store, &run.id, stage);
        store
            .update(&run.id, parse_update(args).unwrap())
            .unwrap()
            .unwrap()
    };
    let session = ["--session", "11111111-aaaa"];
    apply(Stage::Define, &["--activity", "working"]);
    apply(Stage::Build, &[]);
    apply(Stage::Build, &session);
    apply(Stage::Build, &session);
    apply(Stage::Finish, &["--summary", "finish=Completed"]);
    assert!(
        store
            .update("999999", UpdateRun::default())
            .unwrap()
            .is_none()
    );
    let before = std::fs::read(&path).unwrap();
    let invalid = UpdateRun {
        branch: FieldUpdate::Set("invalid branch".into()),
        ..UpdateRun::default()
    };
    assert!(store.update(&run.id, invalid).is_err());
    std::fs::create_dir(path.with_extension("json.tmp")).unwrap();
    assert!(store.update(&run.id, UpdateRun::default()).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(serde_json::to_vec(&store.list().unwrap()).unwrap(), before);
}

#[test]
fn concurrent_creates_keep_all_records_and_unique_ids() {
    let dir = TestDir::new();
    let store = std::sync::Arc::new(RunStore::open(&dir.0.path().join("runs.json")).unwrap());
    let threads: Vec<_> = (0..16)
        .map(|n| {
            let store = store.clone();
            std::thread::spawn(move || {
                store
                    .create(NewRun {
                        title: format!("run {n}"),
                        project: "/work".into(),
                        repository: None,
                        session: None,
                        agent_homes: Default::default(),
                        model_routing: None,
                    })
                    .unwrap()
            })
        })
        .collect();
    let created: Vec<_> = threads
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect();
    let ids: std::collections::HashSet<_> = created.iter().map(|run| run.id.clone()).collect();
    assert_eq!(ids.len(), 16);
    assert_eq!(
        load_runs(&dir.0.path().join("runs.json")).unwrap().len(),
        16
    );
}

#[test]
fn cli_update_options_preserve_set_clear_and_reject_conflicts() {
    let update = parse_update(&[]).unwrap();
    assert_eq!(serde_json::to_value(update).unwrap(), serde_json::json!({}));
    let update = parse_update(&[
        "--activity",
        "Implementing ticket",
        "--ticket-status",
        "https://example.com/42=in-progress",
    ])
    .unwrap();
    let value = serde_json::to_value(update).unwrap();
    assert_eq!(value["activity"], "Implementing ticket");
    assert_eq!(
        value["ticket_status"]["https://example.com/42"],
        "in-progress"
    );
    let update = parse_update(&["--clear-activity"]).unwrap();
    let value = serde_json::to_value(update).unwrap();
    assert_eq!(value.get("activity"), Some(&serde_json::Value::Null));
    for options in [
        vec!["--activity"],
        vec!["--activity", "--clear-activity"],
        vec!["--clear-activity", "--activity", "x"],
        vec!["--unknown"],
        vec!["--current-ticket", "file:///tmp/ticket"],
        vec!["--blocking-reason", ""],
    ] {
        assert!(parse_update(&options).is_err(), "options: {options:?}");
    }
}

#[test]
fn update_refuses_lifecycle_options_and_initialized_mode_changes() {
    for options in [
        &["--rework", "1"][..],
        &["--clear-rework"],
        &["--clear-mode"],
        &["running"],
    ] {
        assert!(parse_update(options).is_err(), "{options:?}");
    }
    for json in [
        r#"{"status":"running"}"#,
        r#"{"rework":1}"#,
        r#"{"blocking_reason":null}"#,
    ] {
        assert!(serde_json::from_str::<UpdateRun>(json).is_err(), "{json}");
    }
    let (_dir, store, id) = event_store();
    store
        .update(&id, parse_update(&["--mode", "balanced"]).unwrap())
        .unwrap();
    assert!(
        store
            .update(&id, parse_update(&["--mode", "full"]).unwrap())
            .is_err()
    );
    let update = serde_json::from_str(r#"{"mode":null}"#).unwrap();
    assert!(store.update(&id, update).is_err());
    assert_eq!(store.get(&id).unwrap().unwrap().mode, Some(Mode::Balanced));
}

/// A stored run for the unit tests of the update field groups, which need a `Run` but no store.
pub(crate) fn sample_run() -> Run {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    new_run(&store, "task")
}

/// An open Finding with id `id`, for unit tests that need recorded Findings.
pub(crate) fn finding(id: &str) -> Finding {
    Finding {
        id: id.into(),
        check: "security".into(),
        location: None,
        text: "Leak".into(),
        reviewed_commit: "abc1234".into(),
        rework: None,
        state: FindingState::Open,
        reason: None,
        fix_commit: None,
        at: 1,
        resolved_at: None,
        review_comment: None,
    }
}

fn selection() -> crate::routing::ModelRouting {
    serde_json::from_value(serde_json::json!({
        "agent": "claude",
        "stages": {
            "build": {"model": "sonnet", "effort": "medium"},
            "check": {"model": "opus", "effort": "high"}
        }
    }))
    .unwrap()
}

fn routed_store(dir: &TestDir) -> (RunStore, Run) {
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = store
        .create(NewRun {
            title: "routed".into(),
            project: "/work/repo".into(),
            repository: None,
            session: None,
            agent_homes: Default::default(),
            model_routing: Some(selection()),
        })
        .unwrap();
    (store, run)
}

fn choice(routing: &ModelRouting, stage: Stage) -> (String, Option<String>) {
    let choice = routing.choice_for(stage).expect("a routed stage");
    (choice.model.clone(), choice.effort.clone())
}

fn pair(model: &str, effort: Option<&str>) -> (String, Option<String>) {
    (model.to_string(), effort.map(str::to_string))
}

#[test]
fn a_stage_override_beats_the_policy_replaces_earlier_ones_clears_and_survives_a_restart() {
    let dir = TestDir::new();
    let (store, run) = routed_store(&dir);
    let routing = |store: &RunStore| store.get(&run.id).unwrap().unwrap().model_routing.unwrap();
    assert_eq!(
        choice(&routing(&store), Stage::Check),
        pair("opus", Some("high"))
    );

    // An override with an effort, and one without that drops the policy's effort.
    store
        .update(
            &run.id,
            update(&[
                "--model-routing",
                "check=sonnet:low",
                "--model-routing",
                "define=haiku",
            ]),
        )
        .unwrap();
    assert_eq!(
        choice(&routing(&store), Stage::Check),
        pair("sonnet", Some("low"))
    );
    assert_eq!(choice(&routing(&store), Stage::Define), pair("haiku", None));
    assert_eq!(
        choice(&routing(&store), Stage::Build),
        pair("sonnet", Some("medium"))
    );
    // The policy's own stages are untouched.
    assert_eq!(routing(&store).stages[&Stage::Check].model, "opus");

    // A new set of overrides replaces the old one, and an unrelated update keeps it.
    store
        .update(&run.id, update(&["--model-routing", "build=opus"]))
        .unwrap();
    assert_eq!(
        choice(&routing(&store), Stage::Check),
        pair("opus", Some("high"))
    );
    assert_eq!(choice(&routing(&store), Stage::Build), pair("opus", None));
    store
        .update(&run.id, update(&["--activity", "later"]))
        .unwrap();
    assert_eq!(choice(&routing(&store), Stage::Build), pair("opus", None));

    let reopened = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    assert_eq!(
        choice(&routing(&reopened), Stage::Build),
        pair("opus", None)
    );

    store
        .update(&run.id, update(&["--clear-model-routing"]))
        .unwrap();
    assert_eq!(
        choice(&routing(&store), Stage::Build),
        pair("sonnet", Some("medium"))
    );
    assert!(routing(&store).overrides.is_empty());
}

#[test]
fn routing_history_survives_replacement_clear_and_restart_and_bounds_growth() {
    let dir = TestDir::new();
    let (store, run) = routed_store(&dir);
    for name in ["opus", "haiku"] {
        store
            .update(
                &run.id,
                update(&["--model-routing", &format!("build={name}")]),
            )
            .unwrap();
    }
    store
        .update(&run.id, update(&["--clear-model-routing"]))
        .unwrap();
    let reopened = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let routing = reopened
        .get(&run.id)
        .unwrap()
        .unwrap()
        .model_routing
        .unwrap();
    for model in ["claude-sonnet-5-5", "claude-opus-5-5", "claude-haiku-5-5"] {
        assert!(routing.allows_model(Stage::Build, model), "{model}");
        assert!(routing.allows_model(Stage::Finish, model), "{model}");
    }
    assert!(!routing.allows_model(Stage::Build, "unrelated"));
    for n in 0..30 {
        store
            .update(
                &run.id,
                update(&["--model-routing", &format!("build=model{n}")]),
            )
            .unwrap();
    }
    let error = store
        .update(&run.id, update(&["--model-routing", "build=overflow"]))
        .unwrap_err();
    assert!(
        error.to_string().contains("at most 32 prior model choices"),
        "{error}"
    );
}

#[test]
fn a_model_routing_selection_recorded_at_start_survives_updates_and_a_restart() {
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let run = store
        .create(NewRun {
            title: "routed".into(),
            project: "/work/repo".into(),
            repository: None,
            session: None,
            agent_homes: Default::default(),
            model_routing: Some(selection()),
        })
        .unwrap();
    assert_eq!(run.model_routing, Some(selection()));
    let run = store
        .update(&run.id, update(&["--activity", "later"]))
        .unwrap()
        .unwrap();
    assert_eq!(run.model_routing, Some(selection()));
    let reopened = RunStore::open(&path).unwrap();
    let run = reopened.get(&run.id).unwrap().unwrap();
    assert_eq!(run.model_routing, Some(selection()));
}

fn update(options: &[&str]) -> UpdateRun {
    parse_update(options).unwrap()
}

#[test]
fn context_is_set_kept_and_cleared_one_field_at_a_time() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = new_run(&store, "task");
    assert_eq!(run.repository.as_deref(), Some("/work/repo"));
    assert!(run.worktree.is_none() && run.tickets.is_empty() && run.summaries.is_empty());

    let run = store
        .update(
            &run.id,
            update(&[
                "--mode",
                "jidoka-fast",
                "--worktree",
                "/work/repo.worktrees/feature",
                "--branch",
                "feature/x",
                "--base-commit",
                "ABCDEF1234",
                "--spec",
                "https://github.com/o/r/issues/1",
                "--pr",
                "https://github.com/o/r/pull/2",
                "--summary",
                "define=Spec written",
            ]),
        )
        .unwrap()
        .unwrap();
    assert_eq!(run.mode, Some(Mode::Fast));
    assert_eq!(run.branch.as_deref(), Some("feature/x"));
    assert_eq!(
        run.base_commit.as_deref(),
        Some("abcdef1234"),
        "stored in lowercase"
    );
    assert_eq!(run.summaries[&Stage::Define], "Spec written");

    // An update that mentions none of the context keeps all of it.
    let kept = store
        .update(&run.id, update(&["--activity", "Working"]))
        .unwrap()
        .unwrap();
    assert_eq!(kept.worktree, run.worktree);
    assert_eq!(kept.spec, run.spec);
    assert_eq!(kept.pr, run.pr);
    assert_eq!(kept.summaries, run.summaries);

    // Each clear flag removes only its own field.
    let cleared = store
        .update(
            &run.id,
            update(&["--clear-pr", "--clear-summary", "define"]),
        )
        .unwrap()
        .unwrap();
    assert!(
        cleared.pr.is_none() && cleared.mode == Some(Mode::Fast) && cleared.summaries.is_empty()
    );
    assert_eq!(cleared.branch.as_deref(), Some("feature/x"));
    assert_eq!(cleared.spec, run.spec);
}

#[test]
fn stage_summaries_survive_later_stages() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = new_run(&store, "task");
    store
        .update(&run.id, update(&["--summary", "define=Planned"]))
        .unwrap();
    store
        .update(
            &run.id,
            parse_update(&["--summary", "build=Built three tickets"]).unwrap(),
        )
        .unwrap();
    let run = store
        .update(
            &run.id,
            parse_update(&["--summary", "define=Planned again"]).unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(run.summaries[&Stage::Define], "Planned again");
    assert_eq!(run.summaries[&Stage::Build], "Built three tickets");
}

#[test]
fn the_ticket_list_is_ordered_and_keeps_progress_when_relisted() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = new_run(&store, "task");
    let run = store
        .update(
            &run.id,
            update(&[
                "--ticket",
                "https://x.test/1 First one",
                "--ticket",
                "docs/t2.md Second",
                "--ticket-status",
                "https://x.test/1=in-progress",
            ]),
        )
        .unwrap()
        .unwrap();
    let view = |run: &Run| {
        run.tickets
            .iter()
            .map(|t| (t.reference.clone(), t.status))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        view(&run),
        [
            ("https://x.test/1".into(), TicketStatus::InProgress),
            ("docs/t2.md".into(), TicketStatus::Pending)
        ]
    );
    // Listing again in a new order with a new ticket keeps the status of the kept ones.
    let run = store
        .update(
            &run.id,
            update(&[
                "--ticket",
                "docs/t2.md Second",
                "--ticket",
                "https://x.test/1 First one",
                "--ticket",
                "docs/t3.md Third",
            ]),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        view(&run),
        [
            ("docs/t2.md".into(), TicketStatus::Pending),
            ("https://x.test/1".into(), TicketStatus::InProgress),
            ("docs/t3.md".into(), TicketStatus::Pending),
        ]
    );
    let run = store
        .update(
            &run.id,
            update(&[
                "--ticket-status",
                "https://x.test/1=done",
                "--ticket-status",
                "docs/t2.md=in-progress",
            ]),
        )
        .unwrap()
        .unwrap();
    assert_eq!(run.tickets[0].status, TicketStatus::InProgress);
    assert_eq!(run.tickets[1].status, TicketStatus::Done);
    let run = store
        .update(&run.id, update(&["--clear-tickets"]))
        .unwrap()
        .unwrap();
    assert!(run.tickets.is_empty());
}

#[test]
fn inconsistent_updates_are_rejected_with_a_reason_and_change_nothing() {
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let run = new_run(&store, "task");
    store
        .update(&run.id, update(&["--ticket", "a A", "--ticket", "b B"]))
        .unwrap();
    let before = fs::read(&path).unwrap();

    for (options, reason) in [
        (
            vec!["--ticket-status", "missing=done"],
            "No ticket missing is listed",
        ),
        (
            vec![
                "--ticket-status",
                "a=in-progress",
                "--ticket-status",
                "b=in-progress",
            ],
            "Only one ticket",
        ),
        // Even with a valid change beside it, nothing is applied.
        (
            vec!["--branch", "other", "--ticket-status", "zzz=done"],
            "No ticket zzz",
        ),
    ] {
        let error = store.update(&run.id, update(&options)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(error.to_string().contains(reason), "{error}");
    }
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(store.get(&run.id).unwrap().unwrap().branch.is_none());
}

#[test]
fn a_mark_records_the_activity_of_the_update_that_created_it() {
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let run = new_run(&store, "task");
    store
        .update(&run.id, parse_update(&["--mode", "balanced"]).unwrap())
        .unwrap();
    assert_eq!(run.timeline[0].activity, None);
    let building = force_advance(&store, &run.id, Some("Writing the code"));
    assert_eq!(
        building.timeline[1].activity.as_deref(),
        Some("Writing the code")
    );
    // An update that adds no mark leaves the pass's activity alone.
    let same = store
        .update(
            &run.id,
            parse_update(&["--activity", "Still going"]).unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(same.timeline.len(), 2);
    assert_eq!(
        same.timeline[1].activity.as_deref(),
        Some("Writing the code")
    );
    // An update that makes a mark, here by starting a ticket, records the activity given with it.
    store
        .update(
            &run.id,
            parse_update(&["--ticket", "https://example.com/1 One"]).unwrap(),
        )
        .unwrap();
    let ticket = store
        .update(
            &run.id,
            parse_update(&[
                "--ticket-status",
                "https://example.com/1=in-progress",
                "--activity",
                "Writing ticket one",
            ])
            .unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        ticket.timeline[2].activity.as_deref(),
        Some("Writing ticket one")
    );
    // A mark made by an advance without an activity does not borrow the previous one.
    let checking = force_advance(&store, &run.id, None);
    assert_eq!(checking.stage, Stage::Check);
    assert_eq!(checking.timeline[3].activity, None);

    // The activity survives a reload from disk, and shows in the serialised run.
    let reloaded = RunStore::open(&path)
        .unwrap()
        .get(&run.id)
        .unwrap()
        .unwrap();
    assert_eq!(
        reloaded.timeline[1].activity.as_deref(),
        Some("Writing the code")
    );
    let json = serde_json::to_value(&reloaded).unwrap();
    assert_eq!(json["timeline"][1]["activity"], "Writing the code");
    assert!(json["timeline"][3].get("activity").is_none());
}

#[test]
fn finishing_a_run_closes_its_window_and_an_update_cannot_reopen_it() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = new_run(&store, "task");
    store
        .update(
            &run.id,
            parse_update(&["--mode", "fast", "--summary", "finish=Completed"]).unwrap(),
        )
        .unwrap();
    advance_to(&store, &run.id, Stage::Finish);
    let done = force_advance(&store, &run.id, None);
    assert!(done.finished_at.is_some());
    let update = store
        .update(
            &run.id,
            parse_update(&["--activity", "Worktree cleaned up"]).unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(update.status, RunStatus::Done);
    assert_eq!(update.finished_at, done.finished_at);
    assert_eq!(update.completion, done.completion);
    assert!(
        store
            .transition(
                &run.id,
                LifecycleRequest::Resume {
                    source: "retry".into()
                }
            )
            .is_err()
    );
    assert!(
        store
            .transition(
                &run.id,
                LifecycleRequest::Block {
                    reason: "retry".into()
                }
            )
            .is_err()
    );
}

#[test]
fn ticket_reports_reject_bad_values_and_unknown_tickets_without_saving() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let created = new_run(&store, "task");
    for args in [
        vec!["--ticket-report", "missing"],
        vec!["--ticket-report", "t1", "bad", "x"],
        vec!["--ticket-report", "t1", "skill", ""],
        vec!["--ticket-report", "t1", "activity", "bad\ntext"],
    ] {
        assert!(parse_update(&args).is_err(), "{args:?}");
    }
    let update = parse_update(&["--ticket-report", "t1", "skill", "jidoka-tdd"]).unwrap();
    assert!(store.update(&created.id, update).is_err());
    assert!(
        store
            .get(&created.id)
            .unwrap()
            .unwrap()
            .ticket_reports
            .is_empty()
    );
}

#[test]
fn sessions_are_recorded_once_validated_and_kept_across_updates() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let created = store
        .create(NewRun {
            title: "t".into(),
            project: "/p".into(),
            repository: None,
            session: Some("11111111-aaaa".into()),
            agent_homes: Default::default(),
            model_routing: None,
        })
        .unwrap();
    assert_eq!(created.sessions, ["11111111-aaaa"]);
    let run = store
        .update(
            &created.id,
            parse_update(&[
                "--session",
                "22222222-bbbb",
                "--session",
                "11111111-aaaa",
                "--session",
                "22222222-bbbb",
            ])
            .unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(run.sessions, ["11111111-aaaa", "22222222-bbbb"]);
    let kept = store
        .update(&created.id, update(&["--activity", "x"]))
        .unwrap()
        .unwrap();
    assert_eq!(kept.sessions, run.sessions);
    for bad in [
        "short",
        "has space in it",
        "../../etc/passwd",
        "semi;colon-id",
        "",
    ] {
        assert!(parse_update(&["--session", bad]).is_err(), "{bad}");
    }
}

#[test]
fn usage_is_replaced_atomically_and_a_failed_save_keeps_the_old_usage() {
    use crate::usage::token_usage::{Usage, UsageStatus};
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let run = new_run(&store, "task");
    assert!(run.usage.is_none());
    store
        .set_usage(&run.id, Usage::not_tracked("first", 1))
        .unwrap();
    fs::create_dir(path.with_extension("json.tmp")).unwrap();
    assert!(
        store
            .set_usage(&run.id, Usage::not_tracked("second", 2))
            .is_err()
    );
    assert_eq!(
        store
            .get(&run.id)
            .unwrap()
            .unwrap()
            .usage
            .unwrap()
            .reason
            .as_deref(),
        Some("first")
    );
    fs::remove_dir(path.with_extension("json.tmp")).unwrap();
    store
        .set_usage(&run.id, Usage::not_tracked("third", 3))
        .unwrap();
    let restarted = RunStore::open(&path).unwrap();
    let usage = restarted.get(&run.id).unwrap().unwrap().usage.unwrap();
    assert_eq!(
        (usage.status, usage.reason.as_deref()),
        (UsageStatus::NotTracked, Some("third"))
    );
    // An unknown run is left alone.
    store.set_usage("nope", Usage::not_tracked("x", 1)).unwrap();
}

#[test]
fn only_subagent_usage_on_another_model_warns_when_a_routed_stage_is_done() {
    use crate::usage::token_usage::Usage;
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let run = new_run(&store, "task");
    let id = run.id.clone();
    let mut runs = store.list().unwrap();
    let mut stored = runs.remove(0);
    stored.status = RunStatus::Done;
    stored.model_routing = serde_json::from_value(
        serde_json::json!({"agent": "claude", "stages": {"define": {"model": "sonnet", "fallbacks": [{"model": "haiku"}]}}}),
    )
    .unwrap();
    fs::write(&path, serde_json::to_string(&[stored]).unwrap()).unwrap();
    let store = RunStore::open(&path).unwrap();
    let usage = |subagents: bool| -> Usage {
        let mut row = serde_json::json!({"stage": "define", "model": "claude-opus-5-5", "input": 10, "output": 5});
        if subagents {
            row["subagents"] = serde_json::json!({"input": 4, "output": 2});
        }
        serde_json::from_value(
            serde_json::json!({"status": "tracked", "collected_at": 1, "rows": [row]}),
        )
        .unwrap()
    };
    store.set_usage(&id, usage(false)).unwrap();
    assert!(store.get(&id).unwrap().unwrap().run_reports.is_empty());
    let mut carried = usage(true);
    carried.rows[0].carried_over = carried.rows[0].subagents;
    store.set_usage(&id, carried).unwrap();
    assert!(store.get(&id).unwrap().unwrap().run_reports.is_empty());
    store.set_usage(&id, usage(true)).unwrap();
    let reports = store.get(&id).unwrap().unwrap().run_reports;
    assert_eq!(reports.len(), 1);
    assert!(
        reports[0].text.ends_with(
            "define subagent usage recorded model claude-opus-5-5 while sonnet or haiku was assigned"
        ),
        "{}",
        reports[0].text
    );
}

#[test]
fn a_later_collection_withdraws_only_the_warnings_its_usage_no_longer_supports() {
    use crate::usage::token_usage::Usage;
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let id = new_run(&store, "task").id;
    store
        .update(
            &id,
            parse_update(&["--run-report", "activity", "Note"]).unwrap(),
        )
        .unwrap();
    let mut stored = store.list().unwrap().remove(0);
    stored.status = RunStatus::Done;
    stored.model_routing = serde_json::from_value(serde_json::json!(
        {"agent": "claude", "stages": {"define": {"model": "sonnet"}, "build": {"model": "sonnet"}}}
    ))
    .unwrap();
    // Writes the edited record and opens a store over it.
    let reopen = |run: &Run| {
        fs::write(&path, serde_json::to_string(&[run]).unwrap()).unwrap();
        RunStore::open(&path).unwrap()
    };
    let usage = |at: u64, define_is_subagent: bool| -> Usage {
        let row = |stage: &str, ticket: &str, subagent: bool| {
            let mut row = serde_json::json!(
                {"stage": stage, "ticket": ticket, "model": "claude-opus-5-5", "input": 10, "output": 5}
            );
            if subagent {
                row["subagents"] = serde_json::json!({"input": 4, "output": 2});
            }
            row
        };
        let rows = [
            row("define", "a", define_is_subagent),
            row("build", "a", true),
            row("build", "b", true),
        ];
        serde_json::from_value(
            serde_json::json!({"status": "tracked", "collected_at": at, "rows": rows}),
        )
        .unwrap()
    };
    let reports = |store: &RunStore| -> Vec<(Stage, String, u64)> {
        let run = store.get(&id).unwrap().unwrap();
        run.run_reports
            .into_iter()
            .map(|report| (report.stage, report.text, report.at))
            .collect()
    };

    let store = reopen(&stored);
    store.set_usage(&id, usage(1, true)).unwrap();
    let first = reports(&store);
    let stages: Vec<_> = first.iter().map(|report| report.0).collect();
    assert_eq!(
        stages,
        [Stage::Define, Stage::Define, Stage::Build],
        "{first:?}"
    );

    // Define's share turns out to be the coordinator's: its warning goes, the others stay.
    store.set_usage(&id, usage(2, false)).unwrap();
    let corrected = [first[0].clone(), first[2].clone()];
    assert_eq!(reports(&store), corrected);

    // A changed override neither rewrites, repeats nor withdraws the warning, even one allowing the model.
    let mut overridden = store.list().unwrap().remove(0);
    for model in ["haiku", "claude-opus-5-5"] {
        overridden.model_routing.as_mut().unwrap().overrides =
            serde_json::from_value(serde_json::json!({"build": {"model": model}})).unwrap();
        let store = reopen(&overridden);
        store.set_usage(&id, usage(3, false)).unwrap();
        store.set_usage(&id, usage(4, false)).unwrap();
        assert_eq!(reports(&store), corrected, "{model}");
    }
}

fn event_store() -> (TestDir, RunStore, String) {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = store
        .create(NewRun {
            title: "task".into(),
            project: "/work".into(),
            repository: None,
            session: None,
            agent_homes: Default::default(),
            model_routing: None,
        })
        .unwrap();
    (dir, store, run.id)
}

#[test]
fn workspace_retry_resumes_its_own_block() {
    let (dir, store, id) = event_store();
    let ready = || LifecycleRequest::WorkspaceReady {
        update: Box::new(parse_update(&["--worktree", "/work/feature"]).unwrap()),
    };
    let blocked = store
        .transition(
            &id,
            LifecycleRequest::WorkspaceBlocked {
                reason: "Missing origin".into(),
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(blocked.status, RunStatus::Blocked);
    let saved = std::fs::read(dir.0.path().join("runs.json")).unwrap();
    let incomplete = LifecycleRequest::WorkspaceReady {
        update: Box::default(),
    };
    let error = store.transition(&id, incomplete).unwrap_err();
    assert_eq!(error.to_string(), "Workspace ready requires a worktree");
    assert_eq!(
        std::fs::read(dir.0.path().join("runs.json")).unwrap(),
        saved
    );
    let resumed = store.transition(&id, ready()).unwrap().unwrap();
    assert_eq!(resumed.status, RunStatus::Running);
    assert_eq!(resumed.worktree.as_deref(), Some("/work/feature"));
    assert_eq!(resumed.events[1].source, Some(LifecycleSource::Workspace));

    let other = new_run(&store, "Manually blocked");
    store
        .transition(
            &other.id,
            LifecycleRequest::Block {
                reason: "User decision".into(),
            },
        )
        .unwrap();
    let manual = store.transition(&other.id, ready()).unwrap().unwrap();
    assert_eq!(manual.status, RunStatus::Blocked);
    assert_eq!(manual.blocking_reason.as_deref(), Some("User decision"));
}

#[test]
fn discard_ends_a_blocked_run_and_retains_its_history() {
    let (_dir, store, id) = event_store();
    store
        .update(
            &id,
            parse_update(&["--worktree", "/work/feature", "--branch", "feature"]).unwrap(),
        )
        .unwrap();
    let blocked = store
        .transition(
            &id,
            LifecycleRequest::Block {
                reason: "Waiting".into(),
            },
        )
        .unwrap()
        .unwrap();
    let discard = || LifecycleRequest::WorkspaceDiscarded {
        worktree: blocked.worktree.clone(),
        branch: blocked.branch.clone(),
    };
    let ended = store.transition(&id, discard()).unwrap().unwrap();
    assert_eq!(ended.status, RunStatus::Done);
    assert_eq!(ended.completion, Some(Completion::Discarded));
    assert!(
        ended.finished_at.is_some(),
        "discard should record when the run ended"
    );
    assert!(
        ended.workspace_removed,
        "discard of a recorded worktree should mark the workspace removed"
    );
    assert_eq!((ended.worktree, ended.branch), (None, None));
    assert_eq!(ended.blocking_reason, None);
    assert_eq!(ended.stage, blocked.stage);
    assert_eq!(ended.events, blocked.events);
    let retried = store.transition(&id, discard()).unwrap().unwrap();
    assert_eq!(retried.finished_at, ended.finished_at);
}

#[test]
fn merged_cleanup_marks_the_workspace_removed_until_a_worktree_is_recorded_again() {
    let (_dir, store, id) = event_store();
    store
        .update(
            &id,
            parse_update(&["--worktree", "/work/feature", "--branch", "feature"]).unwrap(),
        )
        .unwrap();
    let cleanup = |worktree: &str| LifecycleRequest::WorkspaceCleanedUp {
        worktree: Some(worktree.into()),
        branch: Some("feature".into()),
    };
    assert!(
        store.transition(&id, cleanup("/work/other")).is_err(),
        "cleanup of a workspace that differs from the record should be refused"
    );
    let cleaned = store
        .transition(&id, cleanup("/work/feature"))
        .unwrap()
        .unwrap();
    assert!(
        cleaned.workspace_removed,
        "cleanup of a recorded worktree should mark the workspace removed"
    );
    assert_eq!((&cleaned.worktree, &cleaned.branch), (&None, &None));
    assert_eq!(
        cleaned.activity.as_deref(),
        Some("Cleaned up worktree and branch")
    );
    let again = store
        .transition(&id, cleanup("/work/feature"))
        .unwrap()
        .unwrap();
    assert_eq!(again.updated_at, cleaned.updated_at);
    let rerecorded = store
        .update(&id, parse_update(&["--worktree", "/work/next"]).unwrap())
        .unwrap();
    assert!(
        !rerecorded.unwrap().workspace_removed,
        "recording a worktree again should clear the removed marker"
    );
}

#[test]
fn cleaning_up_a_branch_without_a_worktree_does_not_mark_the_workspace_removed() {
    let (_dir, store, id) = event_store();
    store
        .update(&id, parse_update(&["--branch", "feature"]).unwrap())
        .unwrap();
    let cleanup = || LifecycleRequest::WorkspaceCleanedUp {
        worktree: None,
        branch: Some("feature".into()),
    };
    let cleaned = store.transition(&id, cleanup()).unwrap().unwrap();
    assert_eq!((&cleaned.worktree, &cleaned.branch), (&None, &None));
    assert!(
        !cleaned.workspace_removed,
        "a worktree that was never recorded should not read as removed"
    );
    let again = store.transition(&id, cleanup()).unwrap().unwrap();
    assert_eq!(
        again.updated_at, cleaned.updated_at,
        "a repeated cleanup should change nothing"
    );
}

#[test]
fn blocking_and_resuming_record_events_without_touching_the_timeline() {
    let (_dir, store, id) = event_store();
    let block = || LifecycleRequest::Block {
        reason: "Need keys".into(),
    };
    let resume = || LifecycleRequest::Resume {
        source: "User supplied credentials".into(),
    };
    advance_to(&store, &id, Stage::Build);
    assert!(store.transition(&id, resume()).is_err());
    let blocked = store.transition(&id, block()).unwrap().unwrap();
    assert_eq!(blocked.events.len(), 1);
    assert_eq!(blocked.events[0].kind, RunEventKind::Blocked);
    assert_eq!(blocked.events[0].stage, Stage::Build);
    assert_eq!(blocked.events[0].reason.as_deref(), Some("Need keys"));
    assert_eq!(blocked.events[0].at, blocked.updated_at.unwrap());
    assert!(store.transition(&id, block()).is_err());
    let again = store
        .update(
            &id,
            parse_update(&["--activity", "Planning next step"]).unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(again.status, RunStatus::Blocked);
    assert_eq!(again.blocking_reason, blocked.blocking_reason);
    assert_eq!(again.events, blocked.events);
    let resumed = store.transition(&id, resume()).unwrap().unwrap();
    assert_eq!(resumed.events.len(), 2);
    assert_eq!(resumed.events[1].kind, RunEventKind::Resumed);
    assert_eq!(resumed.events[1].stage, Stage::Build);
    assert_eq!(
        resumed.events[1].reason.as_deref(),
        Some("User supplied credentials")
    );
    assert!(resumed.events[0].at <= resumed.events[1].at);
    // Events are not marks: only the stage changes make marks.
    advance_to(&store, &id, Stage::Check);
    let resumed = store.get(&id).unwrap().unwrap();
    assert_eq!(resumed.events.len(), 2);
    let stages: Vec<_> = resumed.timeline.iter().map(|m| m.stage).collect();
    assert_eq!(stages, [Stage::Define, Stage::Build, Stage::Check]);
    let json = serde_json::to_value(&resumed).unwrap();
    assert_eq!(json["events"][0]["kind"], "blocked");
    assert_eq!(json["events"][1]["kind"], "resumed");
}

#[test]
fn a_full_event_list_drops_the_oldest_so_the_last_event_matches_the_status() {
    let (_dir, store, id) = event_store();
    advance_to(&store, &id, Stage::Build);
    let block = |reason: &str| LifecycleRequest::Block {
        reason: reason.into(),
    };
    for _ in 0..=MAX_EVENTS {
        store.transition(&id, block("Need keys")).unwrap();
        store
            .transition(
                &id,
                LifecycleRequest::Resume {
                    source: "Back".into(),
                },
            )
            .unwrap();
    }
    let run = store
        .transition(&id, block("Latest reason"))
        .unwrap()
        .unwrap();
    assert_eq!(run.status, RunStatus::Blocked);
    assert_eq!(run.events.len(), MAX_EVENTS);
    let last = run.events.last().unwrap();
    assert_eq!(last.kind, RunEventKind::Blocked);
    assert_eq!(last.reason.as_deref(), Some("Latest reason"));
}

#[test]
fn an_advance_is_refused_when_the_agent_changes_the_run_during_its_check() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = new_run(&store, "task");
    store
        .update(&run.id, parse_update(&["--mode", "fast"]).unwrap())
        .unwrap();
    let error = store
        .advance(&run.id, AdvanceMetadata::default(), |_| {
            store
                .transition(
                    &run.id,
                    LifecycleRequest::Block {
                        reason: "waiting".into(),
                    },
                )
                .unwrap();
            Ok(Exit::Override {
                reason: "Spec agreed by hand".into(),
            })
        })
        .unwrap_err();
    assert!(
        error.contains("changed while checking"),
        "unexpected error: {error}"
    );
    let current = store.get(&run.id).unwrap().unwrap();
    assert_eq!(current.stage, Stage::Define);
    assert_eq!(current.status, RunStatus::Blocked);
}

#[test]
fn active_ticket_accepts_local_references() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = new_run(&store, "task");
    let updated = store
        .update(
            &run.id,
            parse_update(&[
                "--ticket",
                "/tmp/ticket.md Local ticket",
                "--ticket-status",
                "/tmp/ticket.md=in-progress",
            ])
            .unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(updated.active_ticket().unwrap().reference, "/tmp/ticket.md");
}

#[test]
fn mode_aliases_store_canonical_names() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    for (alias, canonical) in [
        ("fast", "jidoka-fast"),
        ("balanced", "jidoka-balanced"),
        ("full", "jidoka-full"),
    ] {
        assert!(
            crate::run::begin::parse_options("task", &["--mode", alias]).is_ok(),
            "mode alias {alias} should be accepted"
        );
        let run = new_run(&store, "task");
        let updated = store
            .update(&run.id, parse_update(&["--mode", alias]).unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(serde_json::to_value(updated).unwrap()["mode"], canonical);
    }
}

#[test]
fn json_null_clears_and_missing_keeps_each_field_group() {
    let cleared: UpdateRun =
        serde_json::from_str(r#"{"tickets":null,"model_routing":null,"summaries":{"build":null}}"#)
            .unwrap();
    assert!(matches!(cleared.tickets.tickets, FieldUpdate::Clear));
    assert!(matches!(cleared.routing.model_routing, FieldUpdate::Clear));
    let kept: UpdateRun = serde_json::from_str("{}").unwrap();
    assert!(kept.tickets.tickets.is_keep() && kept.routing.model_routing.is_keep());
    assert_eq!(
        serde_json::to_value(&cleared).unwrap()["summaries"],
        serde_json::json!({"build": null})
    );
}

#[test]
fn update_accepts_free_text_that_starts_with_dashes() {
    let update = parse_update(&[
        "--activity",
        "--rework is odd",
        "--finding",
        "code-review",
        "-",
        "--x and --y",
    ])
    .unwrap();
    assert!(matches!(update.activity, FieldUpdate::Set(ref text) if text == "--rework is odd"));

    let error = parse_update(&["--activity", "--summary"]).unwrap_err();
    assert!(error.contains("found --summary, which looks like an option"));
    assert!(parse_update(&["--activity"]).is_err());
}

#[test]
fn only_a_spec_accepts_a_link_to_an_issue_comment() {
    let dir = TestDir::new();
    let store = RunStore::open(&dir.0.path().join("runs.json")).unwrap();
    let run = new_run(&store, "task");
    for link in [
        "https://github.com/o/r/issues/1#issuecomment-8199577037",
        "https://github.example.corp/o/r/issues/1#issuecomment-2",
        "http://forge.example.org:3000/o/r/issues/1#issuecomment-2",
        "https://dev.azure.com/org/project/_workitems/edit/12#345",
        "https://dev.azure.com/org/project/_workitems/edit/12/#345",
    ] {
        let stored = store
            .update(&run.id, update(&["--spec", link]))
            .unwrap()
            .unwrap();
        assert_eq!(stored.spec.as_deref(), Some(link));
        let text = inspect::render(&stored, AgentLiveness::Unknown);
        assert!(text.contains(link), "{text}");
    }
    for link in [
        "https://github.com/o/r/issues/1?a=b",
        "https://github.com/o/r/issues/1?a=b#issuecomment-2",
        "https://github.com/o/r/issues/1#token=abc",
        "https://github.com/o/r/issues/1#issuecomment-12x",
        "https://github.com/o/r/issues/1#issuecomment-",
        "https://github.com/o/r/issues/x#issuecomment-2",
        "https://user:secret@github.com/o/r/issues/1#issuecomment-2",
        "https://github.com/o/r/pull/1#issuecomment-2",
        "https://issues/1#issuecomment-2",
        "https://dev.azure.com/org/project/_workitems/edit/12#",
        "https://example.com/docs/12#345",
        "https://h.example/x?token=s/issues/1#issuecomment-2",
    ] {
        let error = parse_update(&["--spec", link]).unwrap_err();
        // The entry with credentials is refused for those and needs no hint.
        if !link.contains('@') {
            assert!(error.contains("#issuecomment-<number>"), "{link}: {error}");
        }
    }
    let comment = "https://github.com/o/r/issues/1#issuecomment-2";
    let ticket = format!("{comment} title");
    assert!(parse_update(&["--ticket", &ticket]).is_err());
    assert!(parse_update(&["--pr", comment]).is_err());
}
