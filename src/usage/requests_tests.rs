//! Fixture-based tests: small Claude Code logs in a temporary folder, read through the command's own
//! analysis. Nothing here reads a real user's logs.

use super::*;
use crate::{
    run::Run,
    usage::{
        agent_logs::{ReadLimits, Roots},
        request_logs::Category,
        session_attribution::RECORDED_NOT_FOUND,
    },
};
use serde_json::{Value, json};
use std::{fs, time::Duration};
use tempfile::TempDir;

/// 2026-11-05T10:00:00Z.
const T0: u64 = 1_793_872_800_000;
const RUN_A: &str = "1793872800000000001";
fn iso(offset_seconds: u64) -> String {
    crate::timestamps::iso(T0 + offset_seconds * 1000)
}

fn run(id: &str, start: u64, end: Option<u64>, sessions: &[&str]) -> Run {
    serde_json::from_value(json!({
        "id": id, "title": "A title", "gates": [], "project": "/p", "stage": "build", "status": "running",
        "timeline": [{"at": T0 + start * 1000, "stage": "build", "rework": null, "ticket": null}],
        "finished_at": end.map(|s| T0 + s * 1000), "sessions": sessions,
    }))
    .unwrap()
}

struct World {
    dir: TempDir,
}

impl World {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn roots(&self) -> Roots {
        let home = self.dir.path();
        Roots::from_homes(|agent| home.join(agent.name()))
    }

    /// Writes the log of a session.
    fn session(&self, id: &str, lines: &[String]) {
        let path = self
            .dir
            .path()
            .join(format!("claude/projects/slug/{id}.jsonl"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, lines.join("\n") + "\n").unwrap();
    }

    /// Writes any file of the fixture home.
    fn file(&self, relative: &str, lines: &[String]) {
        let path = self.dir.path().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, lines.join("\n") + "\n").unwrap();
    }

    fn analyze(&self, target: &Run, runs: &[Run]) -> RunRequests {
        self.analyze_within(
            target,
            runs,
            Instant::now() + Duration::from_secs(30),
            ReadLimits::default(),
        )
    }

    fn analyze_within(
        &self,
        target: &Run,
        runs: &[Run],
        deadline: Instant,
        limits: ReadLimits,
    ) -> RunRequests {
        analyze(
            target,
            runs,
            &self.roots(),
            T0 + 10_000_000,
            deadline,
            limits,
        )
    }
}

fn bash(command: &str) -> Value {
    json!({"type": "tool_use", "id": "t", "name": "Bash", "input": {"command": command}})
}

fn tool(name: &str) -> Value {
    json!({"type": "tool_use", "id": "t", "name": name, "input": {"file_path": "/SECRET/path"}})
}

fn text() -> Value {
    json!({"type": "text", "text": "SECRET conversation text"})
}

/// One line of a response: Claude Code writes a response once per content block.
fn line(at: u64, message: &str, block: Value, usage: (u64, u64, u64, u64)) -> String {
    json!({
        "type": "assistant", "timestamp": iso(at), "requestId": format!("req-{message}"), "isSidechain": false,
        "message": {"id": message, "model": "claude-test", "role": "assistant", "content": [block],
            "usage": {"input_tokens": usage.0, "cache_read_input_tokens": usage.1,
                      "cache_creation_input_tokens": usage.2, "output_tokens": usage.3}}
    })
    .to_string()
}

fn one(at: u64, message: &str, block: Value) -> String {
    line(at, message, block, (10, 100, 5, 20))
}

fn rows(result: &RunRequests) -> Vec<(Category, u64)> {
    result
        .categories
        .iter()
        .map(|row| (row.category, row.counts.requests))
        .collect()
}

/// The category of a lone request that runs `command`.
fn category_of(command: &str) -> Category {
    let world = World::new();
    world.session("s", &[one(10, "m1", bash(command))]);
    let target = run(RUN_A, 0, Some(100), &["s"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));
    assert_eq!(result.categories.len(), 1, "{command}: {result:?}");
    result.categories[0].category
}

#[test]
fn a_request_counts_once_in_one_category_with_its_largest_tokens() {
    let world = World::new();
    world.session(
        "s",
        &[
            // One response written for two content blocks, the second with higher counts.
            line(10, "m1", bash("git commit -m x"), (10, 100, 5, 7)),
            line(10, "m1", bash("cargo test"), (10, 100, 5, 20)),
            one(20, "m2", text()),
            one(30, "m3", tool("Read")),
        ],
    );
    let target = run(RUN_A, 0, Some(100), &["s"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));

    // A commit and a verification in one request: the commit wins by priority.
    assert_eq!(
        rows(&result),
        [
            (Category::Commit, 1),
            (Category::ReadingEditingAnalysis, 1),
            (Category::TextOnly, 1)
        ]
    );
    assert_eq!(result.total.requests, 3);
    let commit = &result.categories[0].counts.tokens;
    assert_eq!(
        (
            commit.input,
            commit.cache_read,
            commit.cache_write,
            commit.output
        ),
        (Some(10), Some(100), Some(5), Some(20))
    );
    assert_eq!(result.total.tokens.output, Some(60));
}

#[test]
fn each_command_lands_in_the_category_the_rules_give_it() {
    for (command, expected) in [
        (
            "git worktree add -b x ../y origin/develop",
            Category::Workspace,
        ),
        (
            "jidoka run start \"A title\" --agent claude",
            Category::Workspace,
        ),
        ("git commit -m \"Add it\"", Category::Commit),
        ("git add -A && git commit -m x", Category::Commit),
        ("git push -u origin x", Category::PrCreationAndPush),
        (
            "gh pr create --title x --body y",
            Category::PrCreationAndPush,
        ),
        ("git fetch origin develop", Category::PrSynchronization),
        ("git merge origin/develop", Category::PrSynchronization),
        (
            "gh pr view --json mergeStateStatus",
            Category::PrSynchronization,
        ),
        ("gh pr checks 12 --watch", Category::CiWatch),
        ("gh run watch 99", Category::CiWatch),
        (
            "az repos pr create --source-branch x --target-branch develop --title t",
            Category::PrCreationAndPush,
        ),
        (
            "az repos pr update --id 7 --description d",
            Category::PrCreationAndPush,
        ),
        ("az pipelines runs list --branch x", Category::CiWatch),
        ("az pipelines runs show --id 42", Category::CiWatch),
        ("az repos pr policy list --id 7", Category::CiWatch),
        (
            "az devops invoke --area git --resource pullRequestStatuses --route-parameters project=p repositoryId=r pullRequestId=7",
            Category::CiWatch,
        ),
        (
            "az devops invoke --area git --resource pullRequestIterationStatuses --route-parameters iterationId=2",
            Category::CiWatch,
        ),
        (
            "az boards work-item create --title t --type Task",
            Category::ReadingEditingAnalysis,
        ),
        ("az account show", Category::ReadingEditingAnalysis),
        (
            "az devops invoke --area wit --resource workitems",
            Category::ReadingEditingAnalysis,
        ),
        ("az repos pr show --id 7", Category::ReadingEditingAnalysis),
        (
            "fj -H codeberg.org pr create --base develop --head x --body-file b.md t",
            Category::PrCreationAndPush,
        ),
        ("fj pr edit 7 body text", Category::PrCreationAndPush),
        (
            "fj -H codeberg.org pr view 7",
            Category::ReadingEditingAnalysis,
        ),
        (
            "fj --host=codeberg.org pr create --base develop --head x --body-file b.md t",
            Category::PrCreationAndPush,
        ),
        (
            "az devops invoke --resource pullRequests --query Statuses",
            Category::ReadingEditingAnalysis,
        ),
        ("scripts/verify.sh", Category::Verification),
        (
            "cd /repo && cargo clippy --all-targets -- -D warnings",
            Category::Verification,
        ),
        ("FOO=1 cargo test", Category::Verification),
        ("jidoka run inspect 123", Category::ContinuationCheck),
        ("jidoka run check 123 --json", Category::ContinuationCheck),
        ("git worktree list --porcelain", Category::ContinuationCheck),
        (
            "jidoka run update 1 running --activity x",
            Category::StandaloneReporting,
        ),
        (
            "cd /repo && jidoka run update 1 running",
            Category::StandaloneReporting,
        ),
        ("ls -la", Category::ReadingEditingAnalysis),
        (
            "jidoka run update 1 running && ls",
            Category::ReadingEditingAnalysis,
        ),
    ] {
        assert_eq!(category_of(command), expected, "{command}");
    }
}

#[test]
fn a_session_claims_a_run_only_through_an_executed_update_command() {
    let world = World::new();
    // Executed `jidoka run update <id>`: claims.
    world.session(
        "executed",
        &[
            one(
                10,
                "e1",
                bash(&format!("jidoka run update {RUN_A} build running")),
            ),
            one(20, "e2", text()),
        ],
    );
    // The id appears only in a tool result, a prompt and commands that do not run jidoka: no claim.
    world.session(
        "mentioned",
        &[
            json!({"type": "user", "timestamp": iso(5), "message": {"content": [
                {"type": "tool_result", "content": format!("jidoka run update {RUN_A} build running")}]}})
            .to_string(),
            json!({"type": "user", "timestamp": iso(6), "message": {"content": format!("jidoka run update {RUN_A}")}}).to_string(),
            one(10, "n1", bash(&format!("echo jidoka run update {RUN_A}"))),
            one(20, "n2", bash(&format!("cat notes.md # jidoka run update {RUN_A}"))),
        ],
    );
    // Another executed command that changes the run claims it too, not only an update.
    world.session(
        "syncer",
        &[one(30, "i1", bash(&format!("jidoka run sync {RUN_A}")))],
    );
    // An observer only reads the run or hands it review Findings: no claim.
    world.session(
        "observer",
        &[
            one(
                40,
                "o1",
                bash(&format!("jidoka run inspect {RUN_A} --json")),
            ),
            one(45, "o3", bash(&format!("jidoka run check {RUN_A} --json"))),
            one(46, "o4", bash(&format!("jidoka run stats {RUN_A}"))),
            one(
                50,
                "o2",
                bash(&format!(
                    "jidoka run update {RUN_A} --finding review - 'Rename it'"
                )),
            ),
        ],
    );
    let target = run(RUN_A, 0, Some(100), &[]);
    let result = world.analyze(&target, std::slice::from_ref(&target));
    assert_eq!(result.sessions, ["executed", "syncer"]);
    assert_eq!(result.total.requests, 3);
}

#[test]
fn a_command_run_from_inside_a_script_tool_claims_the_run_without_being_a_request() {
    let world = World::new();
    let script_call = json!({"type": "assistant", "isVirtual": true, "timestamp": iso(10),
        "message": {"model": "<synthetic>", "content": [bash(&format!("jidoka run update {RUN_A} build running"))],
            "usage": {"input_tokens": 0, "output_tokens": 0}}})
    .to_string();
    world.session("scripted", &[script_call, one(20, "r1", text())]);
    let target = run(RUN_A, 0, Some(100), &[]);
    let result = world.analyze(&target, std::slice::from_ref(&target));
    assert_eq!(result.sessions, ["scripted"]);
    assert_eq!(result.total.requests, 1);
}

fn call(id: &str, name: &str, input: Value) -> Value {
    json!({"type": "tool_use", "id": id, "name": name, "input": input})
}

/// A virtual line: a tool a script called.
fn scripted(at: u64, name: &str, input: Value) -> String {
    json!({"type": "assistant", "isVirtual": true, "timestamp": iso(at),
        "message": {"model": "<synthetic>", "content": [call(&format!("v{at}"), name, input)],
            "usage": {"input_tokens": 0, "output_tokens": 0}}})
    .to_string()
}

fn scripted_bash(at: u64, command: &str) -> String {
    scripted(at, "Bash", json!({"command": command}))
}

fn result_of(at: u64, id: &str, content: &Value) -> String {
    json!({"type": "user", "timestamp": iso(at),
        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": content}]}})
    .to_string()
}

/// The header of a detached script's outcome.
fn outcome(number: u64) -> String {
    format!(
        r#"<event nonce="e-1" kind="repl-eval" at="{}" eval="{number}" ms="73" status="settled">"#,
        iso(0)
    )
}

#[test]
fn the_commands_of_a_script_count_for_the_response_that_called_it() {
    let world = World::new();
    world.session(
        "s",
        &[
            one(10, "m1", call("r1", "REPL", json!({}))),
            result_of(11, "r1", &json!("done")),
            scripted_bash(11, "git commit -m x"),
            one(20, "m2", call("r2", "REPL", json!({}))),
            result_of(21, "r2", &json!("done")),
            scripted(21, "PowerShell", json!({"command": "cargo test"})),
            // A script that calls another tool besides reporting is not standalone reporting.
            one(30, "m3", call("r3", "REPL", json!({}))),
            result_of(31, "r3", &json!("done")),
            scripted_bash(31, &format!("jidoka run update {RUN_A} build running")),
            scripted(31, "Edit", json!({})),
        ],
    );
    let target = run(RUN_A, 0, Some(100), &["s"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));

    assert_eq!(
        rows(&result),
        [
            (Category::Commit, 1),
            (Category::Verification, 1),
            (Category::ReadingEditingAnalysis, 1)
        ]
    );
    assert_eq!(result.total.requests, 3);
}

#[test]
fn a_detached_scripts_commands_count_for_its_caller_not_the_latest_script() {
    let world = World::new();
    world.session(
        "s",
        &[
            one(10, "m1", call("r1", "REPL", json!({}))),
            result_of(11, "r1", &json!("(dispatched #1)")),
            one(20, "m2", call("r2", "REPL", json!({}))),
            result_of(
                21,
                "r2",
                &json!([{"type": "text", "text": "(dispatched #2)"}]),
            ),
            one(30, "m3", call("p1", "Poll", json!({}))),
            result_of(31, "p1", &json!(outcome(1))),
            scripted_bash(31, "git commit -m x"),
            json!({"type": "attachment", "timestamp": iso(32),
                "attachment": {"type": "poll_events", "envelopes": [outcome(2)]}})
            .to_string(),
            scripted_bash(32, "cargo test"),
            // Reporting from a script stays standalone with a `Poll` in the same response.
            one(40, "m4", call("r3", "REPL", json!({}))),
            one(40, "m4", call("p2", "Poll", json!({}))),
            result_of(41, "r3", &json!("(dispatched #3)")),
            result_of(42, "p2", &json!(outcome(3))),
            scripted_bash(42, &format!("jidoka run update {RUN_A} build running")),
        ],
    );
    let target = run(RUN_A, 0, Some(100), &["s"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));

    // m3 only waited.
    assert_eq!(
        rows(&result),
        [
            (Category::Commit, 1),
            (Category::Verification, 1),
            (Category::StandaloneReporting, 1),
            (Category::ReadingEditingAnalysis, 1)
        ]
    );
}

#[test]
fn a_virtual_line_that_names_its_script_call_counts_for_that_response() {
    let world = World::new();
    let mut named: Value = serde_json::from_str(&scripted_bash(21, "git commit -m x")).unwrap();
    named["ranByToolUseId"] = json!("r1");
    world.session(
        "s",
        &[
            one(10, "m1", call("r1", "REPL", json!({}))),
            one(20, "m2", call("r2", "REPL", json!({}))),
            named.to_string(),
        ],
    );
    let target = run(RUN_A, 0, Some(100), &["s"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));

    assert_eq!(
        rows(&result),
        [(Category::Commit, 1), (Category::ReadingEditingAnalysis, 1)]
    );
}

#[test]
fn a_recorded_codex_log_that_is_too_large_gets_a_note() {
    let world = World::new();
    let path = world.dir.path().join(CODEX_FILE);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    // A sparse file: larger than the reader's limit without writing it.
    fs::File::create(path)
        .unwrap()
        .set_len(65 * 1024 * 1024)
        .unwrap();
    let target = run(RUN_A, 0, Some(100), &["abc"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));
    assert!(
        result
            .notes
            .iter()
            .any(|note| note.contains("larger than 64 MiB")),
        "{:?}",
        result.notes
    );
}

#[test]
fn a_too_large_log_of_another_runs_session_gets_no_note_here() {
    let world = World::new();
    let path = world.dir.path().join(CODEX_FILE);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::File::create(path)
        .unwrap()
        .set_len(65 * 1024 * 1024)
        .unwrap();
    // Another run's session whose log cannot be read: its note is not this run's.
    fs::write(
        world.dir.path().join(CODEX_FILE.replace("abc", "def")),
        codex_meta("def", None),
    )
    .unwrap();
    let target = run(RUN_A, 0, Some(100), &["abc"]);
    let other = run("1793872800000000002", 0, Some(100), &["def"]);
    let result = world.analyze(&target, &[target.clone(), other]);
    let notes = result.notes.join("\n");
    assert!(notes.contains("larger than 64 MiB"), "{notes}");
    assert!(!notes.contains("no usage entries"), "{notes}");
}

#[test]
fn a_run_that_claims_sessions_drops_other_notes_and_keeps_scan_wide_ones() {
    let note = |session: Option<&str>, text: &str| Note {
        session: session.map(str::to_string),
        text: text.to_string(),
    };
    let notes = [
        note(Some("own"), "own note"),
        note(Some("other"), "other note"),
        note(None, "scan-wide note"),
    ];
    assert_eq!(
        run_notes(&notes, &["own"], &[]),
        ["own note", "scan-wide note"]
    );
}

#[test]
fn requests_outside_the_run_are_not_counted() {
    let world = World::new();
    world.session(
        "s",
        &[
            one(5, "early", text()),
            one(50, "inside", text()),
            one(500, "late", text()),
        ],
    );
    let target = run(RUN_A, 10, Some(100), &["s"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));
    assert_eq!(result.total.requests, 1);
}

#[test]
fn the_table_and_the_json_show_the_same_figures_and_none_of_the_log_text() {
    let world = World::new();
    world.session(
        "s",
        &[
            one(10, "m1", bash("git commit -m \"SECRET message\"")),
            one(20, "m2", text()),
            one(30, "m3", tool("Edit")),
        ],
    );
    let target = run(RUN_A, 0, Some(100), &["s"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));

    let table = render_run(&result);
    let json = serde_json::to_string(&result).unwrap();
    for output in [&table, &json] {
        assert!(!output.contains("SECRET"), "{output}");
    }
    let commit_row = table.lines().find(|l| l.contains("commit")).expect(&table);
    assert!(
        commit_row.contains('1') && commit_row.contains("33.3%"),
        "{commit_row}"
    );
    assert!(table.contains("text only") && table.contains("reading, editing, analysis"));
    let parsed: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed["total"]["requests"], 3);
    assert_eq!(parsed["categories"][0]["category"], "commit");
    assert_eq!(parsed["categories"][0]["input"], 10);
}

/// A line as a subagent writes it.
fn sidechain(line: String) -> String {
    let mut value: Value = serde_json::from_str(&line).unwrap();
    value["isSidechain"] = json!(true);
    value.to_string()
}

fn sources(result: &RunRequests) -> Vec<(Category, bool, u64)> {
    result
        .categories
        .iter()
        .map(|row| (row.category, row.subagent, row.counts.requests))
        .collect()
}

#[test]
fn subagent_requests_are_categorized_by_their_own_commands_and_shown_apart() {
    let world = World::new();
    world.session("s", &[one(10, "m1", bash("cargo test"))]);
    world.file(
        "claude/projects/slug/s/subagents/agent-1.jsonl",
        &[
            sidechain(one(20, "sub1", bash("git commit -m x"))),
            sidechain(one(25, "sub2", text())),
            sidechain(one(30, "sub3", call("r1", "REPL", json!({})))),
            result_of(31, "r1", &json!("done")),
            scripted_bash(31, "git push"),
            // The same response as the coordinator's: counted once.
            sidechain(one(10, "m1", bash("cargo test"))),
        ],
    );
    let target = run(RUN_A, 0, Some(100), &["s"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));

    assert_eq!(
        sources(&result),
        [
            (Category::Commit, true, 1),
            (Category::PrCreationAndPush, true, 1),
            (Category::Verification, false, 1),
            (Category::TextOnly, true, 1)
        ]
    );
    assert_eq!(result.total.requests, 4);
    assert_eq!(result.subagents.requests, 3);
    assert!(
        result
            .notes
            .iter()
            .any(|n| n.contains("Subagent requests are included")),
        "{:?}",
        result.notes
    );
    assert!(!result.notes.iter().any(|n| n.contains("coordinator-only")));
    let table = render_run(&result);
    assert!(table.contains("commit (subagents)"), "{table}");
    assert!(table.contains("of which subagents"), "{table}");
    let json = serde_json::to_value(&result).unwrap();
    assert_eq!(json["categories"][0]["subagent"], true);
    assert_eq!(json["subagents"]["requests"], 3);
}

fn copilot_message(at: u64, call: &str, calls: &[Value]) -> String {
    json!({"type": "assistant.message", "timestamp": iso(at), "data": {"messageId": "m", "model": "gpt-test",
        "content": "", "toolRequests": calls, "turnId": "0", "apiCallId": call}})
    .to_string()
}

fn copilot_call(id: &str, name: &str, arguments: Value) -> Value {
    json!({"toolCallId": id, "name": name, "arguments": arguments, "type": "function"})
}

fn copilot_result(at: u64, id: &str, content: &str) -> String {
    json!({"type": "tool.execution_complete", "timestamp": iso(at), "data": {"toolCallId": id, "success": true,
        "result": {"content": content, "detailedContent": "not counted, the model never sees it"}}})
    .to_string()
}

#[test]
fn copilot_requests_are_categorized_by_their_tool_calls_and_subagents_shown_apart() {
    let world = World::new();
    world.file(
        "copilot/session-state/c1/events.jsonl",
        &[
            copilot_message(
                10,
                "a1",
                &[copilot_call(
                    "t1",
                    "bash",
                    json!({"command": "cargo test", "description": "d"}),
                )],
            ),
            copilot_usage(11, "a1", false),
            copilot_result(12, "t1", "ok 12 tests"),
            copilot_message(
                20,
                "a2",
                &[
                    copilot_call("t2", "view", json!({"path": "/p/src/main.rs"})),
                    copilot_call(
                        "t3",
                        "task",
                        json!({"name": "probe", "agent_type": "explore", "prompt": "x"}),
                    ),
                ],
            ),
            copilot_usage(21, "a2", false),
            copilot_result(22, "t2", "fn main() {}"),
            copilot_result(23, "t3", "done"),
            copilot_message(
                30,
                "a3",
                &[copilot_call(
                    "t4",
                    "bash",
                    json!({"command": format!("jidoka run update {RUN_A} build running")}),
                )],
            ),
            copilot_usage(31, "a3", false),
            copilot_result(32, "t4", ""),
            copilot_message(40, "a4", &[]),
            copilot_usage(41, "a4", false),
            // A subagent request, with its own commands.
            copilot_message(
                50,
                "s1",
                &[copilot_call(
                    "t5",
                    "bash",
                    json!({"command": "git commit -m x"}),
                )],
            ),
            copilot_usage(51, "s1", true),
            copilot_result(52, "t5", "[main abc] x"),
            // The result of this call is not in the log, so its output size is unknown.
            copilot_message(
                60,
                "a5",
                &[copilot_call(
                    "t6",
                    "bash",
                    json!({"command": "cargo build"}),
                )],
            ),
            copilot_usage(61, "a5", false),
        ],
    );
    let target = run(RUN_A, 0, Some(100), &["c1"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));

    assert_eq!(
        sources(&result),
        [
            (Category::Commit, true, 1),
            (Category::Verification, false, 2),
            (Category::StandaloneReporting, false, 1),
            (Category::ReadingEditingAnalysis, false, 1),
            (Category::TextOnly, false, 1),
        ]
    );
    let sizes: Vec<_> = result
        .categories
        .iter()
        .map(|row| row.counts.tool_output_bytes)
        .collect();
    // verification: "ok 12 tests" only, because the second request's result is missing.
    assert_eq!(sizes, [Some(12), Some(11), Some(0), Some(16), Some(0)]);
    assert_eq!(result.subagents.requests, 1);
    assert!(result.coordinator_only_sessions.is_empty());
    assert!(
        !result
            .notes
            .iter()
            .any(|n| n.contains("no matching assistant message"))
    );
}

fn codex_usage(at: u64, response: &str) -> String {
    json!({"type": "token_usage_record", "timestamp": iso(at), "payload": {"response_id": response, "turn_id": "turn-1",
        "usage": {"input_tokens": 100, "cached_input_tokens": 40, "cache_write_input_tokens": 0,
                  "output_tokens": 20, "reasoning_output_tokens": 5, "total_tokens": 120}}})
    .to_string()
}

fn copilot_usage(at: u64, call: &str, sub: bool) -> String {
    json!({"type": "session.usage_record", "timestamp": iso(at), "data": {"usage": {"model": "gpt-test", "apiCallId": call,
        "inputTokens": 50, "cacheReadTokens": 10, "cacheWriteTokens": 0, "outputTokens": 7,
        "reasoningTokens": 3, "initiator": if sub {"sub-agent"} else {"user"}}}})
    .to_string()
}

// --- the pooled view --------------------------------------------------------------------------------

use crate::usage::requests_pool::{PoolOptions, pool, render_pool};

fn run_id(n: u64) -> String {
    format!("17938728000000000{n:02}")
}

/// A run with usage that is `tracked`, `partial` or missing, done or still running.
fn pooled_run(n: u64, done: bool, usage: &str) -> Run {
    let mut value = json!({
        "id": run_id(n), "title": format!("Run {n}"), "gates": [], "project": "/p", "stage": "finish",
        "status": if done { "done" } else { "running" },
        "timeline": [{"at": T0, "stage": "build", "rework": null, "ticket": null}],
        "finished_at": done.then_some(T0 + 100_000), "sessions": [format!("s{n}")],
    });
    match usage {
        "tracked" => value["usage"] = json!({"status": "tracked", "collected_at": 0}),
        "partial" => {
            value["usage"] =
                json!({"status": "partial", "notes": ["a log was malformed"], "collected_at": 0})
        }
        _ => {}
    }
    serde_json::from_value(value).unwrap()
}

/// A session of `commits` commit requests and one text request.
fn pooled_session(world: &World, n: u64, commits: u64) {
    let mut lines: Vec<String> = (0..commits)
        .map(|i| one(10 + i, &format!("c{n}-{i}"), bash("git commit -m x")))
        .collect();
    lines.push(one(50, &format!("t{n}"), text()));
    world.session(&format!("s{n}"), &lines);
}

fn pooled_world() -> (World, Vec<Run>) {
    let world = World::new();
    let mut runs = Vec::new();
    for (n, commits) in [0, 1, 2, 3, 10].into_iter().enumerate() {
        let n = n as u64 + 1;
        pooled_session(&world, n, commits);
        runs.push(pooled_run(n, true, "tracked"));
    }
    (world, runs)
}

fn pooled(
    world: &World,
    runs: &[Run],
    options: &PoolOptions,
) -> crate::usage::requests_pool::PooledRequests {
    pool(
        runs,
        &world.roots(),
        T0 + 10_000_000,
        Instant::now() + Duration::from_secs(30),
        ReadLimits::default(),
        options,
    )
}

/// A deadline that has already passed, so reading is out of time without waiting.
fn expired() -> Instant {
    Instant::now()
        .checked_sub(Duration::from_millis(1))
        .unwrap()
}

/// The limits and deadline that cut a reading short, each with the reason it must give.
fn cut_short_readings() -> [(Instant, ReadLimits, &'static str); 2] {
    [
        (
            expired(),
            ReadLimits::default(),
            "reading the session logs took too long",
        ),
        (
            Instant::now() + Duration::from_secs(30),
            ReadLimits { files: 0, bytes: 0 },
            "reading the session logs stopped at its limit on their number and size",
        ),
    ]
}

#[test]
fn a_pooled_run_whose_logs_were_not_read_says_the_reading_was_cut_short() {
    let (world, runs) = pooled_world();
    for (deadline, limits, reason) in cut_short_readings() {
        let result = pool(
            &runs,
            &world.roots(),
            T0 + 10_000_000,
            deadline,
            limits,
            &PoolOptions::default(),
        );
        assert_eq!(result.left_out.len(), runs.len(), "{result:?}");
        for run in &result.left_out {
            assert_eq!(run.reason, reason);
        }
        assert!(
            !result.notes.join("\n").contains("CLAUDE_CONFIG_DIR"),
            "{result:?}"
        );
    }
}

#[test]
fn a_pooled_run_whose_recorded_logs_are_not_there_after_a_complete_reading_says_so() {
    let world = World::new();
    world.session("other", &[one(10, "m1", bash("ls"))]);
    let result = pooled(
        &world,
        &[pooled_run(1, true, "tracked")],
        &PoolOptions::default(),
    );
    assert_eq!(
        result.left_out[0].reason,
        "its recorded session logs were not found in the scanned folders (see CLAUDE_CONFIG_DIR)"
    );
}

#[test]
fn a_cut_short_reading_of_one_run_does_not_say_that_logs_were_not_found() {
    let world = World::new();
    world.session("s", &[one(10, "m1", bash("ls"))]);
    for sessions in [&["s"][..], &[]] {
        let target = run(RUN_A, 0, Some(100), sessions);
        for (deadline, limits, reason) in cut_short_readings() {
            let result =
                world.analyze_within(&target, std::slice::from_ref(&target), deadline, limits);
            assert_eq!(
                result.notes,
                [format!("{reason}; the counts may be incomplete")]
            );
        }
    }
}

#[test]
fn the_pooled_view_shows_spread_and_shares_over_the_completed_runs() {
    let (world, runs) = pooled_world();
    let result = pooled(&world, &runs, &PoolOptions::default());

    assert_eq!(result.included.len(), 5);
    let commit = result
        .categories
        .iter()
        .find(|c| c.category == Category::Commit)
        .unwrap();
    // Requests per run: 0, 1, 2, 3, 10.
    assert_eq!(
        (
            commit.median,
            commit.p25,
            commit.p75,
            commit.min,
            commit.max
        ),
        (2.0, 1.0, 3.0, 0, 10)
    );
    assert_eq!(commit.counts.requests, 16);
    assert_eq!(commit.counts.tokens.input, Some(160));
    let text_only = result
        .categories
        .iter()
        .find(|c| c.category == Category::TextOnly)
        .unwrap();
    assert_eq!(
        (text_only.median, text_only.min, text_only.max),
        (1.0, 1, 1)
    );
    assert_eq!(result.total.requests, 21);
    // 16 of 21 requests, and as many of the fresh tokens because every request is the same size.
    assert!((commit.request_share - 16.0 / 21.0).abs() < 1e-9);
    assert!((commit.fresh_share.unwrap() - 16.0 / 21.0).abs() < 1e-9);

    let table = render_pool(&result);
    let words: Vec<&str> = table
        .lines()
        .find(|l| l.trim_start().starts_with("commit "))
        .expect(&table)
        .split_whitespace()
        .collect();
    assert_eq!(&words[..6], ["commit", "2", "1", "3", "0", "10"], "{table}");
    assert!(table.contains("5 runs"), "{table}");

    let json = serde_json::to_value(&result).unwrap();
    let row = json["categories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["category"] == "commit")
        .unwrap();
    assert_eq!(row["median"], 2.0);
    assert_eq!(row["max"], 10);
    assert_eq!(row["requests"], 16);
}

// --- which run a command updates, and which subagent logs count ---------------------------------------

// --- quotes and wrapper words around an update command -----------------------------------------------

// --- comments, here-strings and wrappers with options ------------------------------------------------

// --- commands as agents write them -------------------------------------------------------------------

// --- Codex commands ---------------------------------------------------------------------------------

const CODEX_FILE: &str = "codex/sessions/2026/11/05/rollout-2026-11-05T10-00-00-abc.jsonl";

fn codex_meta(id: &str, root: Option<&str>) -> String {
    let mut payload = json!({"id": id, "source": "cli"});
    if let Some(root) = root {
        payload["session_id"] = json!(root);
        payload["source"] = json!({"subagent": {"thread_spawn": {"parent_thread_id": root}}});
    }
    json!({"type": "session_meta", "timestamp": iso(0), "payload": payload}).to_string()
}

/// The `turn_context` that gives a Codex response its model: a response without one is not counted.
fn codex_context() -> String {
    json!({"type": "turn_context", "timestamp": iso(0), "payload": {"model": "gpt-test", "turn_id": "turn-1"}}).to_string()
}

/// A `custom_tool_call` whose JavaScript snippet is `snippet`.
fn codex_exec(call: &str, snippet: &str) -> String {
    json!({"type": "response_item", "timestamp": iso(5), "payload": {
        "type": "custom_tool_call", "status": "completed", "call_id": call, "name": "exec", "input": snippet}})
    .to_string()
}

/// An `exec` call that runs these commands, as a JSON string literal each, in one `Promise.allSettled`.
fn codex_exec_commands(call: &str, commands: &[&str]) -> String {
    let calls: Vec<String> = commands
        .iter()
        .map(|c| {
            format!(
                "tools.exec_command({{cmd:{},workdir:\"/w\",max_output_tokens:2000}})",
                serde_json::to_string(c).unwrap()
            )
        })
        .collect();
    codex_exec(
        call,
        &format!(
            "const r=await Promise.allSettled([{}]);text(JSON.stringify(r));",
            calls.join(",")
        ),
    )
}

fn codex_function_call(call: &str, name: &str) -> String {
    json!({"type": "response_item", "timestamp": iso(5), "payload": {
        "type": "function_call", "status": "completed", "call_id": call, "name": name, "arguments": "{}"}})
    .to_string()
}

/// A direct call of the tool `name`.
fn codex_direct_call(call: &str, name: &str, arguments: &Value) -> String {
    json!({"type": "response_item", "timestamp": iso(5), "payload": {"type": "function_call",
        "call_id": call, "name": name, "arguments": arguments.to_string()}})
    .to_string()
}

fn codex_local_shell_call(call: &str, command: &Value) -> String {
    json!({"type": "response_item", "timestamp": iso(5), "payload": {"type": "local_shell_call",
        "call_id": call, "action": {"type": "exec", "command": command}}})
    .to_string()
}

#[test]
fn codex_direct_shell_calls_get_the_category_of_their_command() {
    let commit = "git commit -m x";
    let exec = |arguments: Value| codex_direct_call("c", "exec_command", &arguments);
    let shell = |arguments: Value| codex_direct_call("c", "shell", &arguments);
    let other = Category::ReadingEditingAnalysis;
    let cases = [
        (exec(json!({"cmd": commit})), Category::Commit),
        (
            shell(json!({"command": ["bash", "-lc", commit]})),
            Category::Commit,
        ),
        (
            shell(json!({"command": ["bash", "-ic", commit]})),
            Category::Commit,
        ),
        (
            shell(json!({"command": ["git", "commit", "-m", "x"]})),
            Category::Commit,
        ),
        (
            shell(json!({"command": ["pwsh", "-NoProfile", "-Command", commit]})),
            Category::Commit,
        ),
        (
            codex_local_shell_call("c", &json!(["git", "commit", "-m", "x"])),
            Category::Commit,
        ),
        (codex_function_call("c", "spawn_agent"), other),
        (shell(json!({"command": []})), other),
        (exec(json!({"cmd": "  "})), other),
        (codex_local_shell_call("c", &json!([" "])), other),
        (
            codex_direct_call("c", "apply", &json!({"command": commit})),
            other,
        ),
    ];
    for (call, category) in cases {
        let world = World::new();
        world.file(
            CODEX_FILE,
            &[
                codex_meta("abc", None),
                codex_context(),
                call.clone(),
                codex_usage(10, "r1"),
            ],
        );
        let target = run(RUN_A, 0, Some(100), &["abc"]);
        let result = world.analyze(&target, std::slice::from_ref(&target));
        assert_eq!(rows(&result), [(category, 1)], "{call}");
    }
}

#[test]
fn codex_local_shell_outputs_are_attributed_by_call_id() {
    let world = World::new();
    world.file(
        CODEX_FILE,
        &[
            codex_meta("abc", None),
            codex_context(),
            codex_local_shell_call("immediate", &json!(["git", "commit", "-m", "x"])),
            json!({"type": "response_item", "timestamp": iso(6), "payload": {
                "type": "function_call_output", "call_id": "immediate", "output": "abc"}})
            .to_string(),
            codex_usage(10, "r1"),
            codex_local_shell_call("delayed", &json!(["cargo", "test"])),
            codex_usage(20, "r2"),
            json!({"type": "response_item", "timestamp": iso(21), "payload": {
                "type": "function_call_output", "call_id": "delayed", "output": "passed"}})
            .to_string(),
            // A legacy item id is not a call id and must not claim an unrelated output.
            json!({"type": "response_item", "timestamp": iso(22), "payload": {
                "type": "local_shell_call", "id": "legacy", "action": {
                    "type": "exec", "command": ["cat", "file"]}}})
            .to_string(),
            codex_usage(30, "r3"),
            json!({"type": "response_item", "timestamp": iso(31), "payload": {
                "type": "function_call_output", "call_id": "legacy", "output": "unrelated"}})
            .to_string(),
        ],
    );
    let target = run(RUN_A, 0, Some(100), &["abc"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));
    let sizes: Vec<_> = result
        .categories
        .iter()
        .map(|row| (row.category, row.counts.tool_output_bytes))
        .collect();
    assert_eq!(
        sizes,
        [
            (Category::Commit, Some(3)),
            (Category::Verification, Some(6)),
            (Category::ReadingEditingAnalysis, Some(0)),
        ]
    );
    assert_eq!(result.total.tool_output_bytes, Some(9));
}

#[test]
fn a_codex_direct_call_with_an_execution_item_counts_once_and_keeps_its_output_size() {
    let world = World::new();
    world.file(
        CODEX_FILE,
        &[
            codex_meta("abc", None),
            codex_context(),
            codex_direct_call("a1", "exec_command", &json!({"cmd": "git commit -m x"})),
            json!({"type": "event_msg", "timestamp": iso(6), "payload": {"type": "item_completed",
                "item": {"type": "CommandExecution", "command": ["bash", "-lc", "git commit -m x"]}}})
            .to_string(),
            codex_usage(10, "r1"),
            json!({"type": "response_item", "timestamp": iso(11), "payload": {
                "type": "function_call_output", "call_id": "a1", "output": "done"}})
            .to_string(),
        ],
    );
    let target = run(RUN_A, 0, Some(100), &["abc"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));
    assert_eq!(rows(&result), [(Category::Commit, 1)]);
    assert_eq!(result.several_categories, 0);
    assert_eq!(result.total.tool_output_bytes, Some(4));
}

#[test]
fn codex_responses_get_the_category_of_their_commands_and_other_tool_calls() {
    let world = World::new();
    world.file(
        CODEX_FILE,
        &[
            codex_meta("abc", None),
            codex_context(),
            codex_exec_commands("a1", &["git commit -m x"]),
            codex_usage(10, "r1"),
            // Two commands in one snippet: a verification and a push; the push wins by priority.
            codex_exec_commands("a2", &["cargo test", "git push origin x"]),
            codex_usage(20, "r2"),
            codex_exec(
                "a3",
                "text(await tools.apply_patch(\"*** Begin Patch\\n*** End Patch\"))",
            ),
            codex_usage(30, "r3"),
            codex_function_call("a4", "spawn_agent"),
            codex_usage(40, "r4"),
            codex_usage(50, "r5"),
        ],
    );
    let target = run(RUN_A, 0, Some(100), &["abc"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));
    assert_eq!(
        rows(&result),
        [
            (Category::Commit, 1),
            (Category::PrCreationAndPush, 1),
            (Category::ReadingEditingAnalysis, 2),
            (Category::TextOnly, 1)
        ]
    );
    assert_eq!(result.several_categories, 1);
    assert_eq!(result.total.requests, 5);
}

#[test]
fn a_codex_subagent_rollout_is_categorized_and_shown_on_its_own_lines() {
    let world = World::new();
    world.file(
        CODEX_FILE,
        &[
            codex_meta("abc", None),
            codex_context(),
            codex_exec_commands("a1", &["cargo test"]),
            codex_usage(10, "r1"),
        ],
    );
    world.file(
        "codex/sessions/2026/11/05/rollout-2026-11-05T10-00-30-sub1.jsonl",
        &[
            codex_meta("sub1", Some("abc")),
            codex_context(),
            codex_exec_commands("s1", &["git log -1"]),
            codex_usage(20, "s-r1"),
            codex_usage(30, "s-r2"),
        ],
    );
    let target = run(RUN_A, 0, Some(100), &["abc"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));
    assert_eq!(
        sources(&result),
        [
            (Category::Verification, false, 1),
            (Category::ReadingEditingAnalysis, true, 1),
            (Category::TextOnly, true, 1)
        ]
    );
    assert_eq!(result.subagents.requests, 2);
    assert!(result.coordinator_only_sessions.is_empty());
}

#[test]
fn recorded_sessions_in_an_unscanned_folder_get_their_own_note() {
    let world = World::new();
    let target = run(RUN_A, 0, Some(100), &["elsewhere"]);
    world.session("other", &[one(10, "m1", bash("ls"))]);
    let result = world.analyze(&target, std::slice::from_ref(&target));
    assert_eq!(result.total.requests, 0);
    let note = result.notes.join("\n");
    assert!(note.starts_with(RECORDED_NOT_FOUND), "{note}");
    assert!(note.contains("CLAUDE_CONFIG_DIR"), "{note}");
    assert!(note.contains("elsewhere"), "{note}");
    // The folder to set is the one that holds `projects`, not `projects` itself.
    assert!(!note.contains("claude/projects"), "{note}");

    let unrecorded = run(RUN_A, 0, Some(100), &[]);
    let result = world.analyze(&unrecorded, std::slice::from_ref(&unrecorded));
    assert!(result.notes.join("\n").contains("none was recorded for it"));
}

#[test]
fn a_run_is_read_from_the_claude_home_it_recorded() {
    let world = World::new();
    // The agent ran with CLAUDE_CONFIG_DIR set to another folder than the one this command reads.
    let home = world.dir.path().join("claude-work");
    world.file(
        "claude-work/projects/slug/s1.jsonl",
        &[one(10, "m1", bash("ls"))],
    );
    let mut target = run(RUN_A, 0, Some(100), &["s1"]);
    let unrecorded = world.analyze(&target, std::slice::from_ref(&target));
    assert_eq!(unrecorded.total.requests, 0);

    target
        .agent_homes
        .insert("claude".into(), home.to_str().unwrap().into());
    let result = world.analyze(&target, std::slice::from_ref(&target));
    assert_eq!(result.total.requests, 1);
    assert_eq!(result.sessions, ["s1"]);
}

#[test]
fn recorded_sessions_get_their_note_even_when_no_log_folder_exists() {
    let world = World::new();
    let target = run(RUN_A, 0, Some(100), &["elsewhere"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));
    let note = result.notes.join("\n");
    assert!(note.starts_with(RECORDED_NOT_FOUND), "{note}");
}

// --- PowerShell commands ----------------------------------------------------------------------------

#[test]
fn powershell_commands_get_the_category_of_their_bash_equivalents() {
    let category = |name: &str, command: &str| {
        let world = World::new();
        let block =
            json!({"type": "tool_use", "id": "t", "name": name, "input": {"command": command}});
        world.session("s", &[one(10, "m1", block)]);
        let target = run(RUN_A, 0, Some(100), &["s"]);
        let result = world.analyze(&target, std::slice::from_ref(&target));
        let row = &result.categories[0];
        (row.category, result.total.requests)
    };
    for (bash, powershell) in [
        (
            "cd /p && git commit -m x",
            "Set-Location C:\\p; git commit -m x",
        ),
        (
            "git add . && git commit -m x",
            "git add .; if ($?) { git commit -m x }",
        ),
        ("out=$(git push)", "$out = git push"),
        (
            "cargo test 2>&1 | tail -5",
            "cargo test 2>&1 | Select-Object -Last 5",
        ),
        (
            "jidoka run update 1",
            "& 'C:\\t\\jidoka.exe' run update 1 | out-null",
        ),
        (
            "jidoka run update 1; echo ok",
            "jidoka run update 1; Write-Host ok",
        ),
        (
            "jidoka run update 1 --activity \"$(date)\"",
            "jidoka run update 1 --activity \"$(Get-Date)\"",
        ),
        (
            "jidoka run update 1 --activity \"$(cat note.txt)\"",
            "sl C:\\p; jidoka run update 1 --activity \"$(gc note.txt)\"",
        ),
        (
            "jidoka run inspect 1 | jq .stage",
            "jidoka run inspect 1 | ConvertFrom-Json | Select-Object stage",
        ),
    ] {
        assert_eq!(
            category("PowerShell", powershell),
            category("Bash", bash),
            "{powershell}"
        );
    }
}

#[test]
fn codex_powershell_commands_get_the_category_of_their_bash_equivalents() {
    let category = |shell: &str, command: &str| {
        let world = World::new();
        let state = json!({"type": "world_state", "timestamp": iso(0), "payload": {
            "state": {"environments": {"environments": {"local": {"shell": shell}}}}}});
        world.file(
            CODEX_FILE,
            &[
                codex_meta("abc", None),
                codex_context(),
                state.to_string(),
                codex_exec_commands("a1", &[command]),
                codex_usage(10, "r1"),
            ],
        );
        let target = run(RUN_A, 0, Some(100), &["abc"]);
        let result = world.analyze(&target, std::slice::from_ref(&target));
        rows(&result)
    };
    for (bash, powershell) in [
        (
            "id=1; jidoka run update $id",
            "$id = '1'; jidoka run update $id",
        ),
        (
            "jidoka run update 1",
            "& 'C:\\Program Files\\jidoka\\jidoka.exe' run update 1",
        ),
        (
            "git add . && git commit -m x",
            "git add .; if ($?) { git commit -m x }",
        ),
    ] {
        assert_eq!(
            category("powershell", powershell),
            category("bash", bash),
            "{powershell}"
        );
    }
}

#[test]
fn a_copilot_powershell_call_without_a_command_string_is_another_tool() {
    let world = World::new();
    world.file(
        "copilot/session-state/c1/events.jsonl",
        &[
            copilot_message(
                10,
                "a1",
                &[copilot_call(
                    "t1",
                    "powershell",
                    json!({"command": ["git"]}),
                )],
            ),
            copilot_usage(11, "a1", false),
        ],
    );
    let target = run(RUN_A, 0, Some(100), &["c1"]);
    let result = world.analyze(&target, std::slice::from_ref(&target));
    assert_eq!(rows(&result), [(Category::ReadingEditingAnalysis, 1)]);
}
