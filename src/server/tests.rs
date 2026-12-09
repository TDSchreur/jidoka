use super::*;
use crate::{
    run::{Stage, load_runs},
    test_support::{TestDir, advance_to, new_run},
};
use rocket::{http::Header, local::asynchronous::Client};
use std::fs;

async fn client(dir: &TestDir) -> Client {
    Client::tracked(build_rocket(&dir.0.path().join("runs.json"), DEFAULT_PORT).unwrap())
        .await
        .unwrap()
}

fn at_stage(api: &Client, id: &str, stage: Stage) {
    advance_to(api.rocket().state::<RunStore>().unwrap(), id, stage);
}

/// A run with the given worktree, repository, spec and ticket references, and its id.
fn document_run(
    path: &Path,
    worktree: &Path,
    repository: &Path,
    spec: &str,
    tickets: &[&str],
) -> String {
    let store = RunStore::open(path).unwrap();
    let run = store
        .create(NewRun {
            title: "t".into(),
            project: repository.to_string_lossy().into_owned(),
            repository: Some(repository.to_string_lossy().into_owned()),
            session: None,
            agent_homes: Default::default(),
            model_routing: None,
        })
        .unwrap();
    let tickets: Vec<_> = tickets
        .iter()
        .map(|reference| serde_json::json!({ "reference": reference, "title": "T" }))
        .collect();
    store
        .update(
            &run.id,
            serde_json::from_value(serde_json::json!({
                "worktree": worktree.to_string_lossy(),
                "spec": spec,
                "tickets": tickets,
            }))
            .unwrap(),
        )
        .unwrap();
    run.id
}

/// Fetches the document and returns its status and JSON body.
async fn fetch_document(
    dir: &TestDir,
    id: &str,
    reference: &str,
) -> (HttpStatus, serde_json::Value, Option<String>) {
    let api = client(dir).await;
    let response = api
        .get(format!(
            "/api/runs/{id}/document?reference={}",
            percent_encoding::utf8_percent_encode(reference, percent_encoding::NON_ALPHANUMERIC)
        ))
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await;
    let status = response.status();
    let nosniff = response
        .headers()
        .get_one("X-Content-Type-Options")
        .map(str::to_owned);
    let body = response.into_string().await.unwrap_or_default();
    (
        status,
        serde_json::from_str(&body).unwrap_or_default(),
        nosniff,
    )
}

/// A repository and a worktree beside it, and a run recording `spec` and `tickets`.
fn document_setup(spec: &str, tickets: &[&str]) -> (TestDir, PathBuf, PathBuf, String) {
    let dir = TestDir::new();
    let repository = dir.0.path().join("repo");
    let worktree = dir.0.path().join("repo.worktrees").join("feature");
    fs::create_dir_all(repository.join(".git")).unwrap();
    fs::create_dir_all(worktree.join(".git")).unwrap();
    let id = document_run(
        &dir.0.path().join("runs.json"),
        &worktree,
        &repository,
        spec,
        tickets,
    );
    (dir, repository, worktree, id)
}

#[rocket::async_test]
async fn only_recorded_references_are_served() {
    let (dir, _, worktree, id) = document_setup("spec.md", &["one.md"]);
    fs::write(worktree.join("one.md"), "ticket").unwrap();
    fs::write(worktree.join("other.md"), "other").unwrap();
    let (status, body, _) = fetch_document(&dir, &id, "one.md").await;
    assert_eq!(status, HttpStatus::Ok, "{body}");
    let (status, _, _) = fetch_document(&dir, &id, "other.md").await;
    assert_eq!(status, HttpStatus::Forbidden);
    let (status, _, _) = fetch_document(&dir, "999", "one.md").await;
    assert_eq!(status, HttpStatus::NotFound);
}

#[rocket::async_test]
async fn traversal_out_of_the_roots_is_rejected() {
    let (dir, _, _, id) = document_setup("../../outside.md", &[]);
    fs::write(dir.0.path().join("outside.md"), "secret").unwrap();
    let (status, _, _) = fetch_document(&dir, &id, "../../outside.md").await;
    assert_eq!(status, HttpStatus::Forbidden);
}

// Creating symlinks on Windows needs extra privileges.
#[rocket::async_test]
async fn only_markdown_files_are_served() {
    let (dir, _, worktree, id) = document_setup("notes.txt", &[]);
    fs::write(worktree.join("notes.txt"), "text").unwrap();
    let (status, _, _) = fetch_document(&dir, &id, "notes.txt").await;
    assert_eq!(status, HttpStatus::BadRequest);
}

/// A run with a plan file written in the plans folder beside `runs.json`, recorded as its spec.
fn plan_run(dir: &TestDir, own: bool) -> (String, String) {
    let worktree = dir.0.path().join("wt");
    let runs = dir.0.path().join("runs.json");
    let repository = dir.0.path().join("repo");
    let id = document_run(&runs, &worktree, &repository, "x.md", &[]);
    let other = document_run(&runs, &worktree, &repository, "x.md", &[]);
    let plans = crate::plans::plans_dir(&runs);
    fs::create_dir_all(&plans).unwrap();
    fs::write(plans.join(format!("{id}.md")), "own plan").unwrap();
    fs::write(plans.join(format!("{other}.md")), "other plan").unwrap();
    let wanted = if own { &id } else { &other };
    let plan = plans
        .join(format!("{wanted}.md"))
        .to_string_lossy()
        .into_owned();
    RunStore::open(&runs)
        .unwrap()
        .update(
            &id,
            serde_json::from_value(serde_json::json!({ "spec": plan })).unwrap(),
        )
        .unwrap();
    (id, plan)
}

#[rocket::async_test]
async fn the_runs_own_plan_is_served_without_a_worktree() {
    let dir = TestDir::new();
    let (id, plan) = plan_run(&dir, true);
    let (status, body, _) = fetch_document(&dir, &id, &plan).await;
    assert_eq!(status, HttpStatus::Ok, "{body}");
    assert!(body["html"].as_str().unwrap().contains("own plan"));
}

#[rocket::async_test]
async fn another_runs_plan_is_refused_even_when_recorded() {
    let dir = TestDir::new();
    let (id, plan) = plan_run(&dir, false);
    let (status, body, _) = fetch_document(&dir, &id, &plan).await;
    assert_eq!(status, HttpStatus::Forbidden, "{body}");
}

#[rocket::async_test]
async fn dashboard_page_shows_stage_groups_last_updated_and_rework() {
    let page = dashboard_page().await;
    for group in ["Define", "Build", "Check", "Finish", "Done"] {
        assert!(
            page.contains(&format!("'{group}'")),
            "missing group {group}"
        );
    }
    assert!(page.contains("Needs you"), "missing Needs you label");
    assert!(
        page.contains("runs need you"),
        "missing the andon strip's count"
    );
    assert!(
        page.contains("aria-pressed"),
        "the toggle reports its state"
    );
    assert!(page.contains("document.title"), "the count is in the title");
    assert!(page.contains("m ago"), "missing relative time");
    assert!(
        page.contains("title=${localDateTime(date)}"),
        "exact time tooltip"
    );
    assert!(page.contains("Rework"), "missing Rework label");
    assert!(page.contains("past the cap of"));
}

/// The page with the stylesheet and script it loads, so tests can look for any of their text.
async fn dashboard_page() -> String {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let mut page = String::new();
    for path in [
        "/",
        "/assets/style.css",
        "/assets/app.js",
        "/assets/format.js",
        "/assets/history.js",
    ] {
        page += &api
            .get(path)
            .header(Header::new("Host", "127.0.0.1:4311"))
            .dispatch()
            .await
            .into_string()
            .await
            .unwrap();
    }
    page
}

#[rocket::async_test]
async fn assets_are_served_with_their_content_types() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    for (path, content_type) in [
        ("/assets/app.js", ContentType::JavaScript),
        ("/assets/format.js", ContentType::JavaScript),
        ("/assets/help.js", ContentType::JavaScript),
        ("/assets/history.js", ContentType::JavaScript),
        ("/assets/favicon.svg", ContentType::SVG),
        ("/assets/style.css", ContentType::CSS),
        ("/assets/vendor/preact.js", ContentType::JavaScript),
        ("/assets/vendor/hooks.js", ContentType::JavaScript),
        ("/assets/vendor/htm.js", ContentType::JavaScript),
    ] {
        let response = api
            .get(path)
            .header(Header::new("Host", "127.0.0.1:4311"))
            .dispatch()
            .await;
        assert_eq!(response.status(), HttpStatus::Ok, "{path}");
        assert_eq!(response.content_type(), Some(content_type), "{path}");
        assert_eq!(
            response.headers().get_one("Cache-Control"),
            Some("no-store")
        );
    }
}

/// A served asset as text, with line endings normalised to `\n`: a Windows checkout has CRLF, and tests cut
/// components out of the source at `\n}\n`.
async fn asset(path: &'static str) -> String {
    let dir = TestDir::new();
    client(&dir)
        .await
        .get(path)
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await
        .into_string()
        .await
        .unwrap()
        .replace("\r\n", "\n")
}

#[rocket::async_test]
async fn info_names_the_process_and_build_and_needs_a_local_host() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let response = api
        .get("/api/info")
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await;
    assert_eq!(response.status(), HttpStatus::Ok);
    let info: DashboardIdentity = response.into_json().await.unwrap();
    assert_eq!(info.pid, std::process::id());
    assert_eq!(info.version, current_build());
    let foreign = api
        .get("/api/info")
        .header(Header::new("Host", "attacker.example"))
        .dispatch()
        .await;
    assert_eq!(foreign.status(), HttpStatus::BadRequest);
}

async fn start(api: &Client, body: &str) -> Run {
    let response = api
        .post("/api/runs")
        .header(cli_token_header(api))
        .header(Header::new("Host", "127.0.0.1:4311"))
        .header(ContentType::JSON)
        .body(body)
        .dispatch()
        .await;
    assert_eq!(response.status(), HttpStatus::Created);
    response.into_json().await.unwrap()
}

async fn fetch(api: &Client, id: &str) -> (HttpStatus, Option<Run>) {
    let response = api
        .get(format!("/api/runs/{id}"))
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await;
    (response.status(), response.into_json().await)
}

/// A dashboard whose usage collection reads fixture logs under `home` instead of a user's own.
async fn client_collecting(dir: &TestDir, home: &Path, enabled: bool) -> Client {
    let roots = crate::usage::agent_logs::Roots::from_homes(|agent| home.join(agent.name()));
    let settings = UsageSettings {
        enabled,
        roots,
        budget: std::time::Duration::from_secs(10),
        settle: Vec::new(),
    };
    Client::tracked(
        build_rocket_with(
            &dir.0.path().join("runs.json"),
            DEFAULT_PORT,
            Collector::new(Some(settings)),
        )
        .unwrap(),
    )
    .await
    .unwrap()
}

/// A Claude transcript for a run: one line running a command that names the run, one response at `ts` with `input` tokens.
fn claude_fixture(home: &Path, session: &str, run_id: &str, response: &str, ts: u64, input: u64) {
    let line = serde_json::json!({"type": "assistant", "timestamp": crate::timestamps::iso(ts), "requestId": response,
        "message": {"id": response, "model": "claude-test", "usage": {"input_tokens": input, "output_tokens": 1}}});
    let mention = serde_json::json!({"type": "assistant", "isVirtual": true, "timestamp": crate::timestamps::iso(ts),
        "message": {"model": "<synthetic>", "content": [{"type": "tool_use", "name": "Bash", "input": {"command": format!("jidoka run update {run_id}")}}],
            "usage": {"input_tokens": 0, "output_tokens": 0}}});
    let path = home
        .join("claude/projects/-w")
        .join(format!("{session}.jsonl"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("{mention}\n{line}\n")).unwrap();
}

/// When the run's timeline began: a log entry at that moment is inside the run's window.
async fn began(api: &Client, run: &Run) -> u64 {
    fetch(api, &run.id).await.1.unwrap().timeline[0].at
}

#[rocket::async_test]
async fn usage_is_collected_in_the_background_when_a_run_moves_on() {
    let dir = TestDir::new();
    let home = tempfile::tempdir().unwrap();
    let api = client_collecting(&dir, home.path(), true).await;
    let run = start(&api, r#"{"title":"t","project":"/work"}"#).await;
    claude_fixture(
        home.path(),
        "session-one",
        &run.id,
        "r1",
        began(&api, &run).await,
        42,
    );
    let collector = api.rocket().state::<Collector>().unwrap();

    // Every update collects, even one that changes neither the stage nor the ticket.
    assert_eq!(
        report(&api, &run.id, r#"{"activity":"x"}"#).await.status(),
        HttpStatus::Ok
    );
    collector.wait_idle().await;
    let usage = fetch(&api, &run.id).await.1.unwrap().usage;
    assert_eq!(
        usage.expect("a plain update collects").sessions,
        ["session-one"]
    );

    // Moving to Build collects, without delaying the answer, and records what it found.
    let store = api.rocket().state::<RunStore>().unwrap().clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        let settings = UsageSettings {
            enabled: false,
            roots: crate::usage::agent_logs::Roots::from_homes(|_| Default::default()),
            budget: std::time::Duration::from_secs(5),
            settle: Vec::new(),
        };
        store
            .usage_collection()
            .collect_paused(&store, "missing", &settings, None, ready_tx, release_rx)
            .unwrap();
    });
    ready_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    let response = rocket::tokio::time::timeout(
        std::time::Duration::from_secs(5),
        report(&api, &run.id, "{}"),
    )
    .await;
    release_tx.send(()).unwrap();
    holder.join().unwrap();
    let response = response.expect("update should respond while collection is blocked");
    assert_eq!(response.status(), HttpStatus::Ok);
    collector.wait_idle().await;
    let usage = fetch(&api, &run.id)
        .await
        .1
        .unwrap()
        .usage
        .expect("collected");
    assert_eq!(usage.sessions, ["session-one"]);
    assert_eq!(usage.rows[0].tokens.input, Some(42));

    // Collecting again after finishing gives the same numbers, not double.
    report(&api, &run.id, r#"{"mode":"fast"}"#).await;
    at_stage(&api, &run.id, Stage::Finish);
    let response = api
        .post(format!("/api/runs/{}/advance", run.id))
        .header(cli_token_header(&api))
        .header(Header::new("Host", "127.0.0.1:4311"))
        .header(ContentType::JSON)
        .body(r#"{"force":true,"reason":"CI service unavailable","summaries":{"finish":"Completed"}}"#)
        .dispatch()
        .await;
    assert_eq!(response.status(), HttpStatus::Ok);
    let completed = fetch(&api, &run.id).await.1.unwrap();
    assert_eq!(completed.summaries[&Stage::Finish], "Completed");
    assert_eq!(
        completed.completion,
        Some(crate::run::Completion::Override {
            reason: "CI service unavailable".into()
        })
    );
    collector.wait_idle().await;
    let usage = fetch(&api, &run.id).await.1.unwrap().usage.unwrap();
    assert_eq!(
        usage
            .rows
            .iter()
            .filter_map(|r| r.tokens.input)
            .sum::<u64>(),
        42
    );
}

#[rocket::async_test]
async fn reporting_done_in_finish_is_a_bad_request() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let run = start(&api, r#"{"title":"t","project":"/work"}"#).await;
    at_stage(&api, &run.id, Stage::Finish);
    let response = report(&api, &run.id, r#"{"status":"done"}"#).await;
    assert_eq!(response.status(), HttpStatus::BadRequest);
    let stored = fetch(&api, &run.id).await.1.unwrap();
    assert!(stored.finished_at.is_none());
}

#[rocket::async_test]
async fn run_context_goes_through_the_api_partially_and_is_readable_by_id() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let run = start(
        &api,
        r#"{"title":"t","project":"/work/repo.worktrees/x","repository":"/work/repo"}"#,
    )
    .await;
    assert_eq!(run.repository.as_deref(), Some("/work/repo"));
    // A client that does not know about context still starts runs.
    let plain = start(&api, r#"{"title":"old client","project":"/work"}"#).await;
    assert!(plain.repository.is_none());

    let body = r#"{"mode":"jidoka-full","branch":"feature/x",
        "tickets":[{"reference":"https://x.test/1","title":"One"},{"reference":"docs/2.md","title":"Two"}],
        "ticket_status":{"https://x.test/1":"in-progress"},"summaries":{"define":"Planned"}}"#;
    assert_eq!(report(&api, &run.id, body).await.status(), HttpStatus::Ok);
    // Only the fields that are sent change; null clears one.
    let body = r#"{"branch":null,"summaries":{"build":"Started"}}"#;
    assert_eq!(report(&api, &run.id, body).await.status(), HttpStatus::Ok);

    let (status, stored) = fetch(&api, &run.id).await;
    assert_eq!(status, HttpStatus::Ok);
    let stored = stored.unwrap();
    assert_eq!(stored.mode, Some(crate::run::Mode::Full));
    assert!(stored.branch.is_none());
    assert_eq!(stored.tickets.len(), 2);
    assert_eq!(
        stored.tickets[0].status,
        crate::run::TicketStatus::InProgress
    );
    assert_eq!(stored.summaries.len(), 2);
    // The other run is untouched.
    assert!(fetch(&api, &plain.id).await.1.unwrap().tickets.is_empty());
    assert_eq!(fetch(&api, "999").await.0, HttpStatus::NotFound);
    assert_eq!(fetch(&api, "12a").await.0, HttpStatus::BadRequest);
}

#[rocket::async_test]
async fn full_build_refuses_unverified_ticket_completion_without_saving_any_update_fields() {
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    fs::write(&path, r#"[{"id":"42","title":"Task","project":"/work","mode":"full","stage":"build","status":"running","gates":[],"tickets":[{"reference":"legacy","title":"Old work","status":"done"}]}]"#).unwrap();
    let api = client(&dir).await;

    let no_op = report(
        &api,
        "42",
        r#"{"ticket_status":{"legacy":"done"},"activity":"Continuing legacy run"}"#,
    )
    .await;
    assert_eq!(no_op.status(), HttpStatus::Ok);

    let before = fs::read(&path).unwrap();
    let body = r#"{
        "tickets":[{"reference":"legacy","title":"Renamed work"},{"reference":"work-2","title":"New work"}],
        "ticket_status":{"legacy":"pending","work-2":"done"},
        "activity":"Finishing ticket",
        "run_reports":[{"kind":"activity","text":"Implementation complete"}],
        "sessions":["new-session"]
    }"#;
    let refused = report(&api, "42", body).await;
    assert_eq!(refused.status(), HttpStatus::BadRequest);
    let error = refused.into_string().await.unwrap();
    assert!(error.contains("Ticket work-2"), "{error}");
    assert!(
        error.contains("jidoka run update 42 --ticket-status"),
        "{error}"
    );
    assert!(
        error.contains("include the full updated `--ticket` list"),
        "Expected recovery guidance for a ticket first listed by the refused update. Got {error}"
    );
    assert!(
        error.contains("jidoka run gate 42 tickets-verified"),
        "{error}"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    let unchanged = fetch(&api, "42").await.1.unwrap();
    assert_eq!(unchanged.tickets.len(), 1);
    assert_eq!(unchanged.tickets[0].title, "Old work");
    assert_eq!(unchanged.tickets[0].status, crate::run::TicketStatus::Done);
    assert_eq!(unchanged.activity.as_deref(), Some("Continuing legacy run"));

    let reopened = report(&api, "42", r#"{"ticket_status":{"legacy":"in-progress"}}"#).await;
    assert_eq!(reopened.status(), HttpStatus::Ok);
    let unverified = report(&api, "42", r#"{"ticket_status":{"legacy":"done"}}"#).await;
    assert_eq!(unverified.status(), HttpStatus::BadRequest);
}

#[rocket::async_test]
async fn linked_worktrees_group_under_their_repository_and_cards_show_progress_and_links() {
    let script = asset("/assets/app.js").await;
    // Rows, names, keys and notifications all use the repository, falling back to where the run started.
    assert!(script.contains("const projectOf = (run) => run.repository ?? run.project;"));
    assert!(script.contains("const runKey = (run) => `${projectOf(run)}\\n${run.id}`;"));
    assert!(
        !script.contains("entry.run.project"),
        "grouping never reads the raw path"
    );
    // Cards: a ticket-progress chip and http(s)-only links to the pull request and spec.
    assert!(script.contains("Tickets${' '}${progress.done}/${progress.total}"));
    assert!(script.contains("url.protocol === 'http:' || url.protocol === 'https:'"));
    assert!(script.contains("named('Pull request')"));
    // Detail lists the tickets in order with their status, and the summaries per Stage.
    assert!(script.contains("tickets.map(({ ticket, reports }) =>"));
    assert!(
        asset("/assets/history.js")
            .await
            .contains("run.summaries?.[id]")
    );
}

#[rocket::async_test]
async fn starting_a_run_validates_its_model_routing_selection() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let with =
        |routing: &str| format!(r#"{{"title":"t","project":"/work","model_routing":{routing}}}"#);
    let long = "m".repeat(65);
    for routing in [
        // The earlier shape, with roles and tasks.
        r#"{"agent":"claude","roles":{"strong":{"model":"sonnet"}},"tasks":{"check":"strong"}}"#
            .to_string(),
        // Empty, oversized and unsafe text.
        r#"{"agent":"claude","stages":{"check":{"model":""}}}"#.to_string(),
        format!(r#"{{"agent":"claude","stages":{{"check":{{"model":"{long}"}}}}}}"#),
        r#"{"agent":"claude","stages":{"check":{"model":"son net"}}}"#.to_string(),
        r#"{"agent":"claude","stages":{"check":{"model":"sonnet","effort":"hi\u001b[2Jgh"}}}"#
            .to_string(),
        // Unknown field, unknown stage, unknown agent.
        r#"{"agent":"claude","stages":{},"extra":1}"#.to_string(),
        r#"{"agent":"claude","stages":{"deploy":{"model":"sonnet"}}}"#.to_string(),
        r#"{"agent":"gemini","stages":{}}"#.to_string(),
    ] {
        let response = api
            .post("/api/runs")
            .header(cli_token_header(&api))
            .header(Header::new("Host", "127.0.0.1:4311"))
            .header(ContentType::JSON)
            .body(with(&routing))
            .dispatch()
            .await;
        assert_eq!(response.status(), HttpStatus::BadRequest, "{routing}");
    }
    assert!(
        api.rocket()
            .state::<RunStore>()
            .unwrap()
            .list()
            .unwrap()
            .is_empty()
    );
    let run = start(
        &api,
        &with(r#"{"agent":"codex","stages":{"check":{"model":"gpt-6-astra","effort":"high"}}}"#),
    )
    .await;
    let routing = run.model_routing.unwrap();
    assert_eq!(routing.stages.len(), 1);
}

#[rocket::async_test]
async fn ticket_reports_are_recorded_and_rejected_atomically_via_api() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let run = start(&api, r#"{"title":"t","project":"/work"}"#).await;
    let body = r#"{"tickets":[{"reference":"local=42","title":"One"}],"ticket_reports":[{"ticket":"local=42","kind":"skill","text":"jidoka-tdd"}]}"#;
    assert_eq!(report(&api, &run.id, body).await.status(), HttpStatus::Ok);
    let bad = r#"{"ticket_reports":[{"ticket":"missing","kind":"activity","text":"oops"}]}"#;
    assert_eq!(
        report(&api, &run.id, bad).await.status(),
        HttpStatus::BadRequest
    );
    let saved = fetch(&api, &run.id).await.1.unwrap();
    assert_eq!(saved.ticket_reports.len(), 1);
    assert_eq!(saved.ticket_reports[0].text, "jidoka-tdd");
}

#[rocket::async_test]
async fn the_run_list_carries_the_pull_request_state_the_server_stored() {
    use crate::pr::state::{PrState, PrStatus};
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    let store = RunStore::open(&path).unwrap();
    let run = new_run(&store, "t");
    let pr = "https://github.com/o/r/pull/7";
    advance_to(&store, &run.id, Stage::Finish);
    store
        .update(
            &run.id,
            serde_json::from_str(&format!(
                r#"{{"pr":"{pr}","summaries":{{"finish":"Completed"}}}}"#
            ))
            .unwrap(),
        )
        .unwrap();
    store
        .record_pr_result(
            &run.id,
            PrStatus {
                url: pr.into(),
                state: PrState::Merged,
                reason: None,
                checked_at: 42,
                worktree_in_merge: crate::pr::state::WorktreeInMerge::Contained,
            },
        )
        .unwrap();
    drop(store);
    let api = Client::tracked(build_rocket(&path, DEFAULT_PORT).unwrap())
        .await
        .unwrap();
    let list: serde_json::Value = api
        .get("/api/runs")
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await
        .into_json()
        .await
        .unwrap();
    assert_eq!(
        list[0]["pr_status"],
        serde_json::json!({"url": pr, "state": "merged", "checked_at": 42})
    );
    assert_eq!(
        list[0]["completion"],
        serde_json::json!({"kind":"merged","url":pr})
    );
    assert_eq!(list[0]["summaries"]["finish"], "Completed");
    // An update through the API cannot set it.
    let response = api
        .post(format!("/api/runs/{}", run.id))
        .header(cli_token_header(&api))
        .header(Header::new("Host", "127.0.0.1:4311"))
        .header(ContentType::JSON)
        .body(r#"{"status":"done","summaries":{"finish":"Shipped"},"pr_status":{"state":"open"}}"#)
        .dispatch()
        .await;
    assert_ne!(response.status(), HttpStatus::Ok);
}

/// A pull request host whose pull requests are all merged.
fn merged_host() -> std::sync::Arc<crate::pr::host::FakeHost> {
    std::sync::Arc::new(crate::pr::host::FakeHost::states(&[
        crate::pr::state::PrState::Merged,
    ]))
}

async fn client_with_pr_tool(
    dir: &TestDir,
    tool: std::sync::Arc<dyn crate::pr::host::PrHost + Send + Sync>,
) -> Client {
    Client::tracked(
        build_rocket_with_tool(&dir.0.path().join("runs.json"), DEFAULT_PORT, tool).unwrap(),
    )
    .await
    .unwrap()
}

fn waiting_run(api: &Client, pr: Option<&str>) -> String {
    let store = api.rocket().state::<RunStore>().unwrap();
    let run = new_run(store, "t");
    let pr = pr.map_or(String::new(), |pr| format!(r#","pr":"{pr}""#));
    let update = format!(r#"{{"activity":"Waiting for CI"{pr}}}"#);
    advance_to(store, &run.id, Stage::Finish);
    store
        .update(&run.id, serde_json::from_str(&update).unwrap())
        .unwrap();
    run.id
}

async fn sync<'a>(
    api: &'a Client,
    id: &str,
    token: Option<&str>,
) -> rocket::local::asynchronous::LocalResponse<'a> {
    let mut request = api
        .post(format!("/api/runs/{id}/sync"))
        .header(Header::new("Host", "127.0.0.1:4311"));
    if let Some(token) = token {
        request = request.header(Header::new(TOKEN_HEADER, token.to_string()));
    }
    request.dispatch().await
}

#[rocket::async_test]
async fn syncing_a_run_reads_its_pull_request_and_follows_what_happened_to_it() {
    let dir = TestDir::new();
    let api = client_with_pr_tool(&dir, merged_host()).await;
    let id = waiting_run(&api, Some("https://github.com/o/r/pull/7"));
    let token = session_token(&api).await;
    let response = sync(&api, &id, Some(&token)).await;
    assert_eq!(response.status(), HttpStatus::Ok);
    let body: serde_json::Value = response.into_json().await.unwrap();
    assert_eq!(body["state"], "merged");
    let run = &api.rocket().state::<RunStore>().unwrap().list().unwrap()[0];
    assert_eq!(run.status, crate::run::RunStatus::Done);
    assert_eq!(run.activity, None);
}

#[rocket::async_test]
async fn syncing_needs_the_session_token_and_a_run_with_a_pull_request() {
    let dir = TestDir::new();
    let api = client_with_pr_tool(&dir, merged_host()).await;
    let with_pr = waiting_run(&api, Some("https://github.com/o/r/pull/7"));
    let without_pr = waiting_run(&api, None);
    let token = session_token(&api).await;
    assert_eq!(
        sync(&api, &with_pr, None).await.status(),
        HttpStatus::Forbidden
    );
    assert_eq!(
        sync(&api, &with_pr, Some("wrong")).await.status(),
        HttpStatus::Forbidden
    );
    assert_eq!(
        sync(&api, &without_pr, Some(&token)).await.status(),
        HttpStatus::NotFound
    );
    assert_eq!(
        sync(&api, "999", Some(&token)).await.status(),
        HttpStatus::NotFound
    );
    assert_eq!(
        sync(&api, "abc", Some(&token)).await.status(),
        HttpStatus::BadRequest
    );
    let runs = api.rocket().state::<RunStore>().unwrap().list().unwrap();
    assert!(
        runs.iter()
            .all(|run| run.activity.as_deref() == Some("Waiting for CI"))
    );
}

#[rocket::async_test]
async fn create_update_and_restart_preserve_cli_json_contract() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let response = api
        .post("/api/runs")
        .header(cli_token_header(&api))
        .header(Header::new("Host", "127.0.0.1:4311"))
        .header(ContentType::JSON)
        .body(r#"{"title":"<task>","project":"/work"}"#)
        .dispatch()
        .await;
    assert_eq!(response.status(), HttpStatus::Created);
    let created: Run = response.into_json().await.unwrap();
    assert_eq!(created.stage as u8, Stage::Define as u8);
    assert!(created.updated_at.is_some());
    let response = api
        .post(format!("/api/runs/{}", created.id))
        .header(cli_token_header(&api))
        .header(Header::new("Host", "127.0.0.1:4311"))
        .header(ContentType::JSON)
        .body("{}")
        .dispatch()
        .await;
    assert_eq!(response.status(), HttpStatus::Ok);
    let restarted = client(&dir).await;
    let saved: serde_json::Value = restarted
        .get("/api/runs")
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await
        .into_json()
        .await
        .unwrap();
    assert_eq!(saved[0]["id"], created.id);
    assert_eq!(saved[0]["title"], "<task>");
    assert_eq!(saved[0]["stage"], "define");
    assert_eq!(
        serde_json::from_slice::<Vec<Run>>(&fs::read(dir.0.path().join("runs.json")).unwrap())
            .unwrap()
            .len(),
        1
    );
}

#[rocket::async_test]
async fn rejects_bad_host_origin_content_type_and_invalid_json_without_mutation() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let host = api
        .get("/api/runs")
        .header(Header::new("Host", "attacker.example"))
        .dispatch()
        .await;
    assert_eq!(host.status(), HttpStatus::BadRequest);
    let wrong_port = api
        .get("/api/runs")
        .header(Header::new("Host", "127.0.0.1:4312"))
        .dispatch()
        .await;
    assert_eq!(wrong_port.status(), HttpStatus::BadRequest);
    let origin = api
        .post("/api/runs")
        .header(cli_token_header(&api))
        .header(Header::new("Host", "127.0.0.1:4311"))
        .header(ContentType::JSON)
        .header(Header::new("Origin", "https://example.test"))
        .body(r#"{"title":"x","project":"/"}"#)
        .dispatch()
        .await;
    assert_eq!(origin.status(), HttpStatus::Forbidden);
    let content_type = api
        .post("/api/runs")
        .header(cli_token_header(&api))
        .header(Header::new("Host", "127.0.0.1:4311"))
        .header(ContentType::Plain)
        .body(r#"{"title":"x","project":"/"}"#)
        .dispatch()
        .await;
    assert_eq!(content_type.status(), HttpStatus::Forbidden);
    let invalid = api
        .post("/api/runs")
        .header(cli_token_header(&api))
        .header(Header::new("Host", "127.0.0.1:4311"))
        .header(ContentType::JSON)
        .body("{")
        .dispatch()
        .await;
    assert_eq!(invalid.status(), HttpStatus::BadRequest);
    let saved: Vec<Run> = api
        .get("/api/runs")
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await
        .into_json()
        .await
        .unwrap();
    assert!(saved.is_empty());
    assert_eq!(
        fs::read(dir.0.path().join("runs.json")).unwrap_or_default(),
        b""
    );
}

fn cli_token_header(api: &Client) -> Header<'static> {
    let token = api.rocket().state::<CliToken>().unwrap();
    Header::new(CLI_TOKEN_HEADER, token.0.clone())
}

async fn session_token(api: &Client) -> String {
    let page = api
        .get("/")
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await
        .into_string()
        .await
        .unwrap();
    assert!(!page.contains(TOKEN_PLACEHOLDER));
    page.split("name=\"session-token\" content=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("the page carries the session token")
        .to_owned()
}

async fn delete<'a>(
    api: &'a Client,
    id: &str,
    headers: &[(&'static str, String)],
) -> rocket::local::asynchronous::LocalResponse<'a> {
    let mut request = api.delete(format!("/api/runs/{id}"));
    for (name, value) in headers {
        request = request.header(Header::new(*name, value.clone()));
    }
    request.dispatch().await
}

#[rocket::async_test]
async fn delete_removes_only_the_record_and_survives_restart() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let store = api.rocket().state::<RunStore>().unwrap();
    let kept = new_run(store, "kept");
    let token = session_token(&api).await;
    // A request without an Origin (curl) and the dashboard's own same-origin requests are allowed.
    for origin in [
        None,
        Some("http://127.0.0.1:4311"),
        Some("http://localhost:4311"),
    ] {
        let run = new_run(store, "gone");
        let mut headers = vec![
            ("Host", "127.0.0.1:4311".to_string()),
            (TOKEN_HEADER, token.clone()),
        ];
        headers.extend(origin.map(|origin| ("Origin", origin.to_string())));
        let response = delete(&api, &run.id, &headers).await;
        assert_eq!(
            response.status(),
            HttpStatus::NoContent,
            "origin {origin:?}"
        );
    }
    let remaining = load_runs(&dir.0.path().join("runs.json")).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, kept.id);
    let restarted = client(&dir).await;
    assert_eq!(
        restarted
            .rocket()
            .state::<RunStore>()
            .unwrap()
            .list()
            .unwrap()
            .len(),
        1
    );
}

#[rocket::async_test]
async fn each_server_start_has_its_own_session_token() {
    let (first, second) = (TestDir::new(), TestDir::new());
    let (first, second) = (client(&first).await, client(&second).await);
    let (a, b) = (session_token(&first).await, session_token(&second).await);
    assert_eq!(a.len(), 64);
    assert_ne!(a, b);
    assert_eq!(a, session_token(&first).await);
}

async fn report<'a>(
    api: &'a Client,
    id: &str,
    body: &str,
) -> rocket::local::asynchronous::LocalResponse<'a> {
    api.post(format!("/api/runs/{id}"))
        .header(cli_token_header(api))
        .header(Header::new("Host", "127.0.0.1:4311"))
        .header(ContentType::JSON)
        .body(body)
        .dispatch()
        .await
}

#[rocket::async_test]
async fn update_refuses_a_stage_field_and_done_outside_finish() {
    let dir = TestDir::new();
    let path = dir.0.path().join("runs.json");
    fs::write(
        &path,
        r#"[{"id":"42","title":"old","gates":[],"project":"/work","stage":"define","status":"running"}]"#,
    )
    .unwrap();
    let api = client(&dir).await;
    let response = report(&api, "42", r#"{"stage":"build","status":"running"}"#).await;
    assert_ne!(response.status(), HttpStatus::Ok);
    let response = report(
        &api,
        "42",
        r#"{"status":"done","summaries":{"finish":"Shipped"}}"#,
    )
    .await;
    assert_eq!(response.status(), HttpStatus::BadRequest);
    let response = report(&api, "42", "{}").await;
    let body: serde_json::Value = response.into_json().await.unwrap();
    assert_eq!(body["id"], "42");
    assert_eq!(body["stage"], "define");
}

async fn post_status(api: &Client, route: &str, token: Option<&str>) -> HttpStatus {
    let body = if route == "/api/runs" {
        r#"{"title":"x","project":"/work"}"#
    } else {
        "{}"
    };
    let mut request = api
        .post(route.to_owned())
        .header(Header::new("Host", "127.0.0.1:4311"))
        .header(ContentType::JSON)
        .body(body);
    if let Some(token) = token {
        request = request.header(Header::new(CLI_TOKEN_HEADER, token.to_owned()));
    }
    request.dispatch().await.status()
}

#[rocket::async_test]
async fn post_requires_the_cli_token_and_refuses_the_page_token() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let cli = api.rocket().state::<CliToken>().unwrap().0.clone();
    let page = session_token(&api).await;
    assert_ne!(cli, page);
    for route in ["/api/runs", "/api/runs/1"] {
        assert_eq!(
            post_status(&api, route, None).await,
            HttpStatus::Unauthorized
        );
        assert_eq!(
            post_status(&api, route, Some(&page)).await,
            HttpStatus::Unauthorized
        );
        assert_eq!(
            post_status(&api, route, Some("wrong")).await,
            HttpStatus::Unauthorized
        );
    }
    assert_eq!(
        post_status(&api, "/api/runs", Some(&cli)).await,
        HttpStatus::Created
    );
    assert!(
        load_runs(&dir.0.path().join("runs.json"))
            .unwrap()
            .iter()
            .all(|run| run.title == "x")
    );
}

#[rocket::async_test]
async fn the_token_is_checked_before_the_body_is_parsed() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let post = |route: &'static str, host: &'static str, content_type, token: bool, body| {
        let mut request = api
            .post(route)
            .header(Header::new("Host", host))
            .header(content_type)
            .body(body);
        if token {
            request = request.header(cli_token_header(&api));
        }
        request.dispatch()
    };
    for route in ["/api/runs", "/api/runs/1"] {
        for body in ["{not json", r#"{"unknown":1}"#, ""] {
            let host = "127.0.0.1:4311";
            let no_token = post(route, host, ContentType::JSON, false, body).await;
            assert_eq!(
                no_token.status(),
                HttpStatus::Unauthorized,
                "{route} {body}"
            );
            let evil = "evil.example:4311";
            let bad_shape = post(route, evil, ContentType::JSON, true, body).await;
            assert_eq!(bad_shape.status(), HttpStatus::Forbidden, "{route} {body}");
            let wrong_type = post(route, host, ContentType::Plain, true, body).await;
            assert_eq!(wrong_type.status(), HttpStatus::Forbidden, "{route} {body}");
        }
    }
}

#[rocket::async_test]
async fn the_cli_token_is_in_no_response() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let cli = api.rocket().state::<CliToken>().unwrap().0.clone();
    let create = api
        .post("/api/runs")
        .header(cli_token_header(&api))
        .header(Header::new("Host", "127.0.0.1:4311"))
        .header(ContentType::JSON)
        .body(r#"{"title":"x","project":"/work"}"#);
    let created = create.dispatch().await;
    assert_eq!(created.status(), HttpStatus::Created);
    let mut bodies = vec![created.into_string().await.unwrap()];
    for route in ["/", "/api/runs", "/api/runs/1", "/api/info"] {
        let response = api
            .get(route)
            .header(Header::new("Host", "127.0.0.1:4311"))
            .dispatch()
            .await;
        assert!(!response.headers().iter().any(|h| h.value().contains(&cli)));
        bodies.push(response.into_string().await.unwrap_or_default());
    }
    assert!(bodies.iter().all(|body| !body.contains(&cli)));
}

#[rocket::async_test]
async fn run_api_exposes_gate_status_and_skipped_checks() {
    let dir = TestDir::new();
    fs::write(dir.0.path().join("runs.json"), r#"[{"id":"42","title":"t","project":"/work","mode":"jidoka-fast","stage":"build","status":"running","gates":[{"gate":"verified","stage":"build","rework":null,"passed":false,"evidence":"Tests failed","commit":null,"ticket":null}]}]"#).unwrap();
    let api = client(&dir).await;
    let response = api
        .get("/api/runs/42")
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await;
    assert_eq!(response.status(), HttpStatus::Ok);
    let body: serde_json::Value =
        serde_json::from_str(&response.into_string().await.unwrap()).unwrap();
    let gates = body["stage_gates"].as_array().unwrap();
    let build = gates.iter().find(|s| s["stage"] == "build").unwrap();
    let verified = build["gates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["name"] == "verified")
        .unwrap();
    assert_eq!(verified["status"], "failed");
    assert_eq!(verified["results"][0]["evidence"], "Tests failed");
    assert_eq!(body["checks"]["skipped"][0]["name"], "code-review");
    assert!(
        body["checks"]["skipped"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("no check stage")
    );
    let finish = gates.iter().find(|s| s["stage"] == "finish").unwrap();
    assert_eq!(finish["gates"][0]["status"], "unknown");
}

#[rocket::async_test]
async fn stage_exits_preserve_passes_and_distinguish_refused_and_forced_advances() {
    let dir = TestDir::new();
    fs::write(dir.0.path().join("runs.json"), r#"[{"id":"42","title":"t","project":"/work","mode":"balanced","stage":"build","status":"running","gates":[]}]"#).unwrap();
    let api = client(&dir).await;
    let advance = |body| {
        api.post("/api/runs/42/advance")
            .header(cli_token_header(&api))
            .header(Header::new("Host", "127.0.0.1:4311"))
            .header(ContentType::JSON)
            .body(body)
    };
    let body = r#"{"activity":"Reviewing","summaries":{"build":"Built and verified"},"sessions":["new-session"]}"#;
    let path = dir.0.path().join("runs.json");
    let before = fs::read(&path).unwrap();
    let refused = advance(body).dispatch().await;
    assert_eq!(refused.status(), HttpStatus::BadRequest);
    assert!(
        refused
            .into_string()
            .await
            .unwrap()
            .contains("Build has no ticket plan")
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    let unchanged = fetch(&api, "42").await.1.unwrap();
    assert!(
        unchanged.stage_exits.is_empty(),
        "Refused advance recorded stage exits: {:?}",
        unchanged.stage_exits
    );
    assert!(
        unchanged.summaries.is_empty() && unchanged.sessions.is_empty(),
        "Refused advance changed summaries or sessions: {:?}, {:?}",
        unchanged.summaries,
        unchanged.sessions
    );
    assert!(
        unchanged.activity.is_none(),
        "Refused advance recorded activity: {:?}",
        unchanged.activity
    );

    let plan = report(&api, "42", r#"{"unticketed":true}"#).await;
    assert_eq!(plan.status(), HttpStatus::Ok);
    assert_eq!(advance(body).dispatch().await.status(), HttpStatus::Ok);
    let after = fetch(&api, "42").await.1.unwrap();
    assert_eq!(after.stage, Stage::Check);
    assert_eq!(after.summaries[&Stage::Build], "Built and verified");
    assert_eq!(after.sessions, ["new-session"]);
    assert_eq!(after.activity.as_deref(), Some("Reviewing"));
    assert_eq!(
        after.timeline.last().unwrap().activity.as_deref(),
        Some("Reviewing")
    );
    let accepted = after.stage_exits;
    assert_eq!(accepted[0].gates[0].name, crate::stages::Gate::TicketsDone);

    let ticket = report(
        &api,
        "42",
        r#"{"tickets":[{"reference":"local-1","title":"Follow-up work"}]}"#,
    )
    .await;
    assert_eq!(ticket.status(), HttpStatus::Ok);
    assert_eq!(
        advance(r#"{"force":true,"reason":"Checks unavailable"}"#)
            .dispatch()
            .await
            .status(),
        HttpStatus::Ok
    );
    let details = fetch(&api, "42").await.1.unwrap();
    assert_eq!(details.stage_exits[0], accepted[0]);
    assert_eq!(
        details.stage_exits[1].outcome,
        crate::run::ExitOutcome::Override {
            reason: "Checks unavailable".into(),
        }
    );
    let dashboard = run_detail::detail(&details, &crate::git::ReadOnlyGit, false).unwrap();
    let passes = dashboard["stage_gates"].as_array().unwrap();
    assert_eq!(passes[0]["gates"][0]["status"], "passed");
    assert_eq!(passes[1]["gates"][0]["status"], "bypassed");
    let finish = passes
        .iter()
        .find(|pass| pass["stage"] == "finish")
        .unwrap();
    assert_eq!(finish["gates"][1]["name"], "no-open-findings");
    assert_eq!(finish["gates"][1]["status"], "passed");
    assert_eq!(finish["gates"][2]["status"], "awaiting-live-check");
}

#[rocket::async_test]
async fn attention_in_dashboard_responses_preserves_legacy_block_reasons() {
    let dir = TestDir::new();
    let runs: Vec<_> = [
        ("41", "Context compaction in progress"),
        ("42", "Context compaction in progress"),
        ("43", "An unfamiliar failure"),
    ]
    .into_iter()
    .map(|(id, reason)| {
        let mut run = serde_json::json!({
            "id": id, "title": "task", "project": "/work", "stage": "build",
            "status": "blocked", "blocking_reason": reason, "gates": []
        });
        if id == "41" {
            run["block_source"] = serde_json::json!("pause");
        }
        run
    })
    .collect();
    fs::write(
        dir.0.path().join("runs.json"),
        serde_json::to_vec(&runs).unwrap(),
    )
    .unwrap();
    let api = client(&dir).await;
    let list = api
        .get("/api/runs")
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await;
    let list: Vec<serde_json::Value> = list.into_json().await.unwrap();
    for (id, expected) in [("41", false), ("42", false), ("43", true)] {
        let listed = list.iter().find(|entry| entry["id"] == id).unwrap();
        assert_eq!(listed["needs_you"], expected, "list entry for run {id}");
        let detail = api
            .get(format!("/api/runs/{id}"))
            .header(Header::new("Host", "127.0.0.1:4311"))
            .dispatch()
            .await;
        let detail: serde_json::Value = detail.into_json().await.unwrap();
        assert_eq!(detail["needs_you"], expected, "detail for run {id}");
        assert_eq!(detail["status"], "blocked");
        assert_eq!(detail["blocking_reason"], listed["blocking_reason"]);
    }
}

#[rocket::async_test]
async fn run_list_and_detail_say_whether_usage_is_collected() {
    let dir = TestDir::new();
    let home = TestDir::new();
    fs::write(
        dir.0.path().join("runs.json"),
        r#"[{"id":"42","title":"t","project":"/work","stage":"build","status":"running","gates":[]}]"#,
    )
    .unwrap();
    for (api, expected) in [
        (client_collecting(&dir, home.0.path(), true).await, true),
        (client_collecting(&dir, home.0.path(), false).await, false),
        (client(&dir).await, false),
    ] {
        let list: Vec<serde_json::Value> = api
            .get("/api/runs")
            .header(Header::new("Host", "127.0.0.1:4311"))
            .dispatch()
            .await
            .into_json()
            .await
            .unwrap();
        assert_eq!(list[0]["usage_collection"], expected);
        let detail: serde_json::Value = api
            .get("/api/runs/42")
            .header(Header::new("Host", "127.0.0.1:4311"))
            .dispatch()
            .await
            .into_json()
            .await
            .unwrap();
        assert_eq!(detail["usage_collection"], expected);
    }
}

#[rocket::async_test]
async fn check_selection_explains_missing_diff_and_is_not_computed_on_list() {
    let dir = TestDir::new();
    fs::write(dir.0.path().join("runs.json"), r#"[{"id":"42","title":"t","project":"/work","mode":"jidoka-balanced","stage":"check","status":"running","gates":[]}]"#).unwrap();
    let api = client(&dir).await;
    let list = api
        .get("/api/runs")
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await;
    let list: serde_json::Value = serde_json::from_str(&list.into_string().await.unwrap()).unwrap();
    assert!(list[0].get("stage_gates").is_none());
    assert!(list[0].get("checks_unavailable").is_none());
    let detail = api
        .get("/api/runs/42")
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await;
    let detail: serde_json::Value =
        serde_json::from_str(&detail.into_string().await.unwrap()).unwrap();
    assert_eq!(
        detail["checks_unavailable"],
        "Record the worktree to select checks"
    );
    assert!(detail.get("checks").is_none());

    let run: Run = serde_json::from_value(serde_json::json!({
        "id": "43", "title": "t", "project": "/work", "mode": "jidoka-balanced",
        "stage": "check", "status": "running", "gates": [],
        "worktree": dir.0.path().join("missing"), "base_commit": "abcdef0"
    }))
    .unwrap();
    let failure = run_detail::detail(&run, &crate::git::ReadOnlyGit, false).unwrap();
    assert!(
        failure["checks_unavailable"]
            .as_str()
            .unwrap()
            .contains("Could not inspect the changed paths")
    );
}

#[rocket::async_test]
async fn run_details_preserve_recorded_skips_after_check() {
    let dir = TestDir::new();
    fs::write(dir.0.path().join("runs.json"), r#"[{"id":"42","title":"t","project":"/work","mode":"jidoka-balanced","stage":"finish","status":"running","gates":[{"gate":"checks-recorded","stage":"check","rework":1,"passed":true,"evidence":null,"commit":"abc","ticket":null,"check":"code-review","skipped_checks":[{"name":"security","reason":"no matching path"}]}]}]"#).unwrap();
    let api = client(&dir).await;
    let response = api
        .get("/api/runs/42")
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await;
    let body: serde_json::Value =
        serde_json::from_str(&response.into_string().await.unwrap()).unwrap();
    assert_eq!(body["recorded_skipped_checks"][0]["name"], "security");
    assert_eq!(
        body["recorded_skipped_checks"][0]["reason"],
        "no matching path"
    );
    assert_eq!(body["recorded_skipped_rework"], 1);
    // An older run has no Stage exits, so its earlier Stages have no recorded gate evidence.
    let check = body["stage_gates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pass| pass["stage"] == "check")
        .unwrap();
    assert!(check.get("exit").is_none());
    assert_eq!(check["gates"][0]["status"], "unknown");
    assert!(body.get("model_route").is_none());
}

/// The detail as `GET /api/runs/42` returns it for a single stored run.
async fn run_detail_body(dir: &TestDir, run: serde_json::Value) -> serde_json::Value {
    fs::write(
        dir.0.path().join("runs.json"),
        serde_json::to_string(&[run]).unwrap(),
    )
    .unwrap();
    let api = client(dir).await;
    let response = api
        .get("/api/runs/42")
        .header(Header::new("Host", "127.0.0.1:4311"))
        .dispatch()
        .await;
    assert_eq!(response.status(), HttpStatus::Ok);
    serde_json::from_str(&response.into_string().await.unwrap()).unwrap()
}

fn exit(
    stage: &str,
    rework: Option<u32>,
    to: &str,
    outcome: serde_json::Value,
) -> serde_json::Value {
    let mut exit =
        serde_json::json!({ "stage": stage, "rework": rework, "to": to, "at": 1, "gates": [] });
    exit.as_object_mut()
        .unwrap()
        .extend(outcome.as_object().unwrap().clone());
    exit
}

#[rocket::async_test]
async fn run_details_after_rework_prefer_the_latest_accepted_check_exit() {
    let dir = TestDir::new();
    let mut accepted_check = exit(
        "check",
        Some(1),
        "finish",
        serde_json::json!({ "outcome": "accepted" }),
    );
    accepted_check["skipped_checks"] =
        serde_json::json!([{ "name": "security", "reason": "no matching path" }]);
    let body = run_detail_body(&dir, serde_json::json!({
        "id": "42", "title": "t", "project": "/work", "mode": "jidoka-balanced",
        "stage": "finish", "status": "running", "rework": 1,
        "model_routing": { "agent": "claude", "stages": { "check": { "model": "opus", "effort": "high" } } },
        "gates": [{
            "gate": "checks-recorded", "stage": "check", "rework": 1, "passed": true, "evidence": null,
            "commit": "abc", "ticket": null, "check": "code-review",
            "skipped_checks": [{ "name": "legacy", "reason": "from the gate result" }]
        }],
        "stage_exits": [
            exit("define", None, "build", serde_json::json!({ "outcome": "accepted" })),
            exit("build", None, "check", serde_json::json!({ "outcome": "accepted" })),
            exit("check", None, "build", serde_json::json!({ "outcome": "rework", "number": 1, "finding": "F1" })),
            exit("build", Some(1), "check", serde_json::json!({ "outcome": "accepted" })),
            accepted_check,
        ],
    }))
    .await;

    assert_eq!(body["recorded_skipped_checks"][0]["name"], "security");
    assert_eq!(body["recorded_skipped_rework"], 1);
    let passes: Vec<_> = body["stage_gates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pass| {
            (
                pass["stage"].clone(),
                pass["rework"].clone(),
                pass["exit"]["outcome"].clone(),
            )
        })
        .collect();
    let row = |stage: &str, rework: serde_json::Value, outcome: &str| {
        (serde_json::json!(stage), rework, serde_json::json!(outcome))
    };
    assert_eq!(
        passes,
        [
            row("define", serde_json::Value::Null, "accepted"),
            row("build", serde_json::Value::Null, "accepted"),
            row("check", serde_json::Value::Null, "rework"),
            row("build", serde_json::json!(1), "accepted"),
            row("check", serde_json::json!(1), "accepted"),
            (
                serde_json::json!("finish"),
                serde_json::json!(1),
                serde_json::Value::Null
            ),
        ]
    );
    assert_eq!(body["model_route"]["agent"], "claude");
    assert_eq!(body["model_route"]["stages"][0]["stage"], "check");
    assert_eq!(body["model_route"]["stages"][0]["model"], "opus");
    assert_eq!(body["model_route"]["stages"][0]["override"], false);
}

/// A Git repository at `path` with one commit; returns that commit.
fn committed_repository(path: &Path) -> String {
    fs::create_dir_all(path).unwrap();
    let git = |args: &[&str]| crate::git::fixture::run_git(path, args);
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "base"]);
    git(&["rev-parse", "HEAD"])
}

#[rocket::async_test]
async fn run_details_show_current_assessment_next_to_differing_recorded_evidence() {
    let dir = TestDir::new();
    let worktree = dir.0.path().join("work");
    let base = committed_repository(&worktree);
    let mut reworked_check = exit(
        "check",
        None,
        "build",
        serde_json::json!({ "outcome": "rework", "number": 1, "finding": "F1" }),
    );
    reworked_check["gates"] =
        serde_json::json!([{ "name": "checks-recorded", "status": "passed" }]);
    let body = run_detail_body(&dir, serde_json::json!({
        "id": "42", "title": "t", "project": "/work", "mode": "jidoka-balanced",
        "stage": "check", "status": "running", "rework": 1,
        "worktree": worktree, "base_commit": base,
        "gates": [{
            "gate": "checks-recorded", "stage": "check", "rework": null, "passed": true, "evidence": null,
            "commit": "abc", "ticket": null, "check": "code-review",
            "skipped_checks": [{ "name": "security", "reason": "no matching path" }]
        }],
        "stage_exits": [
            exit("define", None, "build", serde_json::json!({ "outcome": "accepted" })),
            exit("build", None, "check", serde_json::json!({ "outcome": "accepted" })),
            reworked_check,
            exit("build", Some(1), "check", serde_json::json!({ "outcome": "accepted" })),
        ],
    }))
    .await;

    // No accepted Check exit yet, so the recorded skips come from the gate result of the first pass.
    assert_eq!(body["recorded_skipped_checks"][0]["name"], "security");
    assert_eq!(body["recorded_skipped_rework"], serde_json::Value::Null);
    // The current selection, made from the worktree now, skips nothing; the recorded skips stay.
    assert_eq!(body["checks"]["applicable"][0]["name"], "code-review");
    assert_eq!(body["checks"]["skipped"], serde_json::json!([]));
    assert!(body.get("checks_unavailable").is_none());
    let checks: Vec<_> = body["stage_gates"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|pass| pass["stage"] == "check")
        .collect();
    assert_eq!(checks.len(), 2);
    assert_eq!(checks[0]["exit"]["outcome"], "rework");
    assert_eq!(checks[0]["gates"][0]["status"], "passed");
    assert!(checks[1].get("exit").is_none());
    assert_eq!(checks[1]["rework"], 1);
    let current = checks[1]["gates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|gate| gate["name"] == "checks-recorded")
        .unwrap();
    assert_ne!(current["status"], "passed");
    assert!(body.get("model_route").is_none());
}

#[test]
fn a_second_dashboard_in_the_same_data_folder_reports_already_running() {
    let dir = TestDir::new();
    let runs = dir.0.path().join("runs.json");
    let launch = |rocket: Rocket<Build>| {
        let quiet = rocket.figment().clone().merge(("log_level", "off"));
        rocket.configure(quiet)
    };
    let (sender, receiver) = std::sync::mpsc::channel();
    let first = launch(build_rocket(&runs, 0).unwrap()).attach(rocket::fairing::AdHoc::on_liftoff(
        "Report test server",
        move |rocket| {
            let _ = sender.send((rocket.config().port, rocket.shutdown()));
            Box::pin(async {})
        },
    ));
    let thread = std::thread::spawn(move || rocket::execute(first.launch()).is_ok());
    let (port, shutdown) = receiver
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the first dashboard should lift off");
    let found = crate::discovery::running(dir.0.path()).expect("the first dashboard is found");
    assert_eq!(found.port, port);

    let second = rocket::execute(launch(build_rocket(&runs, 0).unwrap()).launch()).unwrap();
    let stop = second
        .state::<LiftoffStopSlot>()
        .unwrap()
        .0
        .lock()
        .unwrap()
        .take();
    assert!(matches!(stop, Some(LiftoffStop::AlreadyRunning)));
    assert_eq!(crate::discovery::running(dir.0.path()).unwrap().port, port);

    shutdown.notify();
    assert!(thread.join().unwrap());
}

async fn post_json(api: &Client, route: &str, body: serde_json::Value) -> (HttpStatus, String) {
    let response = api
        .post(route.to_string())
        .header(Header::new("Host", "127.0.0.1:4311"))
        .header(ContentType::JSON)
        .header(cli_token_header(api))
        .body(body.to_string())
        .dispatch()
        .await;
    let status = response.status();
    (status, response.into_string().await.unwrap_or_default())
}

#[rocket::async_test]
async fn groups_are_managed_through_the_api_and_a_grouped_run_cannot_be_deleted() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let run = new_run(api.rocket().state::<RunStore>().unwrap(), "t");
    let (status, body) = post_json(
        &api,
        "/api/groups",
        serde_json::json!({"title": "g", "spec": "https://example.com/spec", "runs": [run.id]}),
    )
    .await;
    assert_eq!(status, HttpStatus::Created);
    let group: serde_json::Value = serde_json::from_str(&body).unwrap();
    let id = group["id"].as_str().unwrap().to_string();
    assert!(id.starts_with('g'));

    // The session token deletes runs, and a group member is refused with the way out.
    let token = session_token(&api).await;
    let headers = [
        ("Host", "127.0.0.1:4311".to_string()),
        (TOKEN_HEADER, token),
    ];
    let response = delete(&api, &run.id, &headers).await;
    assert_eq!(response.status(), HttpStatus::Conflict);
    let message = response.into_string().await.unwrap();
    assert!(message.contains(&format!("jidoka group remove {id} {}", run.id)));

    // A second group cannot take the run, and a nonempty group cannot be deleted.
    let (_, other) = post_json(
        &api,
        "/api/groups",
        serde_json::json!({"title": "h", "spec": "https://example.com/other"}),
    )
    .await;
    let other: serde_json::Value = serde_json::from_str(&other).unwrap();
    let other = other["id"].as_str().unwrap();
    let (status, _) = post_json(
        &api,
        &format!("/api/groups/{other}/add"),
        serde_json::json!({"run": run.id}),
    )
    .await;
    assert_eq!(status, HttpStatus::Conflict);
    let (status, _) = post_json(
        &api,
        &format!("/api/groups/{id}/delete"),
        serde_json::json!(null),
    )
    .await;
    assert_eq!(status, HttpStatus::Conflict);

    let (status, _) = post_json(
        &api,
        &format!("/api/groups/{id}/remove"),
        serde_json::json!({"run": run.id}),
    )
    .await;
    assert_eq!(status, HttpStatus::Ok);
    assert_eq!(
        delete(&api, &run.id, &headers).await.status(),
        HttpStatus::NoContent
    );
    let (status, _) = post_json(
        &api,
        &format!("/api/groups/{id}/delete"),
        serde_json::json!(null),
    )
    .await;
    assert_eq!(status, HttpStatus::Ok);

    // Writes need the CLI token like every other POST.
    assert_eq!(
        post_status(&api, "/api/groups", None).await,
        HttpStatus::Unauthorized
    );
}

#[rocket::async_test]
async fn cli_pr_result_updates_the_cache_and_the_run_together() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let run = start(&api, r#"{"title":"t","project":"/work"}"#).await;
    let pr = "https://github.com/o/r/pull/7";
    report(&api, &run.id, &format!(r#"{{"pr":"{pr}"}}"#)).await;
    let response = api
        .post(format!("/api/runs/{}/pr-status", run.id))
        .header(cli_token_header(&api))
        .header(Header::new("Host", "127.0.0.1:4311"))
        .header(ContentType::JSON)
        .body(format!(
            r#"{{"url":"{pr}","state":"closed","checked_at":123}}"#
        ))
        .dispatch()
        .await;
    assert_eq!(response.status(), HttpStatus::Ok);
    let saved = fetch(&api, &run.id).await.1.unwrap();
    assert_eq!(saved.status, crate::run::RunStatus::Blocked);
    let status = saved.pr_status.unwrap();
    assert_eq!(status.state, crate::pr::state::PrState::Closed);
    assert_eq!(status.checked_at, 123);
}

#[rocket::async_test]
async fn cli_pr_result_distinguishes_discarded_and_missing_runs() {
    let dir = TestDir::new();
    let api = client(&dir).await;
    let run = start(&api, r#"{"title":"t","project":"/work"}"#).await;
    let pr = "https://github.com/o/r/pull/7";
    report(&api, &run.id, &format!(r#"{{"pr":"{pr}"}}"#)).await;
    for (id, url, expected) in [
        (
            &*run.id,
            "https://github.com/o/r/pull/8",
            HttpStatus::Conflict,
        ),
        ("999999999", pr, HttpStatus::NotFound),
    ] {
        let response = api
            .post(format!("/api/runs/{id}/pr-status"))
            .header(cli_token_header(&api))
            .header(Header::new("Host", "127.0.0.1:4311"))
            .header(ContentType::JSON)
            .body(format!(
                r#"{{"url":"{url}","state":"merged","checked_at":123}}"#
            ))
            .dispatch()
            .await;
        assert_eq!(response.status(), expected);
    }
    let saved = fetch(&api, &run.id).await.1.unwrap();
    assert_eq!(saved.status, crate::run::RunStatus::Running);
    assert!(saved.pr_status.is_none());
}

#[test]
fn ports_are_numbers_from_1_to_65535() {
    assert_eq!(parse_port("4400"), Ok(4400));
    for bad in ["0", "65536", "-1", "abc", ""] {
        assert!(parse_port(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_free_port_is_chosen_when_the_default_is_taken() {
    let taken = std::net::TcpListener::bind((LOOPBACK_HOST, 0)).unwrap();
    let port = taken.local_addr().unwrap().port();
    assert_eq!(choose_port(None, port), Ok(0));
}

#[test]
fn a_requested_port_that_is_taken_is_an_error() {
    let taken = std::net::TcpListener::bind((LOOPBACK_HOST, 0)).unwrap();
    let port = taken.local_addr().unwrap().port();
    let error = choose_port(Some(port), DEFAULT_PORT).unwrap_err();
    assert!(error.contains("already in use"), "{error}");
}

#[test]
fn dashboard_options_set_the_port_and_the_usage_switch_in_any_order() {
    assert_eq!(parse_dashboard_options(&[], None), Ok((None, true)));
    assert_eq!(
        parse_dashboard_options(&["--no-usage", "--port", "4400"], None),
        Ok((Some(4400), false))
    );
    assert_eq!(
        parse_dashboard_options(&["--port", "4400"], Some("off")),
        Ok((Some(4400), false))
    );
    for on in [None, Some(""), Some("on"), Some("1"), Some("true")] {
        assert!(parse_dashboard_options(&[], on).unwrap().1, "{on:?}");
    }
    for off in ["off", "OFF", " false ", "0", "no"] {
        assert!(!parse_dashboard_options(&[], Some(off)).unwrap().1, "{off}");
    }
    for bad in [
        &["--port"][..],
        &["--port", "0"],
        &["--port", "1", "--port", "2"],
        &["--nope"],
        &["4400"],
    ] {
        assert!(parse_dashboard_options(bad, None).is_err(), "{bad:?}");
    }
}
