//! One fixture per agent, read through both reports: Token usage and the request analysis must agree on the
//! responses they count and on their tokens, whichever agent wrote the log.

use super::*;
use crate::{
    run::Run,
    usage::{self, requests, session_attribution},
};
use ruzstd::encoding::{CompressionLevel, compress_to_vec};
use serde_json::json;
use std::{cell::RefCell, time::Duration};

/// 2026-11-05T10:00:00Z.
const T0: u64 = 1_793_872_800_000;
const RUN: &str = "1793872800000000001";

thread_local! {
    /// The log files read on this test's thread, in order.
    static FILES_READ: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn note_file_read(path: &Path) {
    FILES_READ.with_borrow_mut(|files| files.push(path.to_path_buf()));
}

fn iso(offset_seconds: u64) -> String {
    crate::timestamps::iso(T0 + offset_seconds * 1000)
}

fn command() -> String {
    format!("jidoka run update {RUN} build running")
}

/// A command that only reads the run's state.
fn read_command() -> String {
    format!("jidoka run inspect {RUN}")
}

/// Two responses; the first one runs a command that names the run.
fn claude_log() -> Vec<String> {
    let response = |at: u64, id: &str, content: serde_json::Value, usage: serde_json::Value| {
        json!({"type": "assistant", "timestamp": iso(at), "requestId": format!("req-{id}"), "isSidechain": false,
            "message": {"id": id, "model": "claude-test", "role": "assistant", "content": [content], "usage": usage}})
        .to_string()
    };
    vec![
        response(
            10,
            "m1",
            json!({"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": command()}}),
            json!({"input_tokens": 100, "cache_read_input_tokens": 50, "cache_creation_input_tokens": 10, "output_tokens": 20}),
        ),
        response(
            20,
            "m2",
            json!({"type": "text", "text": "done"}),
            json!({"input_tokens": 200, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0, "output_tokens": 30}),
        ),
    ]
}

fn codex_log() -> Vec<String> {
    let record = |at: u64, id: &str, input: u64, cached: u64, output: u64| {
        json!({"type": "token_usage_record", "timestamp": iso(at), "payload": {"response_id": id, "turn_id": "turn-1",
            "usage": {"input_tokens": input, "cached_input_tokens": cached, "output_tokens": output}}})
        .to_string()
    };
    vec![
        json!({"type": "session_meta", "timestamp": iso(0), "payload": {"id": "cdx1", "session_id": "cdx1", "source": "cli"}}).to_string(),
        json!({"type": "turn_context", "timestamp": iso(0), "payload": {"model": "gpt-test", "turn_id": "turn-1"}}).to_string(),
        json!({"type": "response_item", "timestamp": iso(5), "payload": {"type": "custom_tool_call", "name": "exec", "call_id": "c1",
            "input": format!("tools.exec_command({{cmd: \"{}\"}})", command())}}).to_string(),
        record(10, "r1", 150, 50, 20),
        record(20, "r2", 200, 0, 30),
    ]
}

fn copilot_log() -> Vec<String> {
    let record = |at: u64, call: &str, input: u64, read: u64, output: u64| {
        json!({"type": "session.usage_record", "timestamp": iso(at), "data": {"usage": {"model": "gpt-test", "apiCallId": call,
            "inputTokens": input, "cacheReadTokens": read, "outputTokens": output, "initiator": "agent"}}})
        .to_string()
    };
    vec![
        json!({"type": "assistant.message", "timestamp": iso(9), "data": {"apiCallId": "a1", "content": "", "toolRequests": [
            {"toolCallId": "t1", "name": "bash", "arguments": {"command": command()}}]}}).to_string(),
        record(10, "a1", 160, 50, 20),
        record(20, "a2", 200, 0, 30),
    ]
}

#[test]
fn usage_and_requests_count_the_same_responses_and_tokens_for_every_agent() {
    let logs = [
        ("Claude Code", "claude/projects/slug/s1.jsonl", claude_log()),
        (
            "Codex",
            "codex/sessions/2026/11/05/rollout-2026-11-05T10-00-00-cdx1.jsonl",
            codex_log(),
        ),
        (
            "Copilot",
            "copilot/session-state/cop1/events.jsonl",
            copilot_log(),
        ),
    ];
    for (agent, file, lines) in logs {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, lines.join("\n") + "\n").unwrap();
        let roots = Roots::from_homes(|agent| home.path().join(agent.name()));
        let target: Run = serde_json::from_value(json!({
            "id": RUN, "title": "t", "gates": [], "project": "/p", "stage": "build", "status": "running",
            "timeline": [{"at": T0, "stage": "build", "rework": null, "ticket": null}],
            "finished_at": T0 + 100_000, "sessions": [],
        }))
        .unwrap();
        let runs = std::slice::from_ref(&target);
        let (now, deadline) = (T0 + 1_000_000, Instant::now() + Duration::from_secs(30));

        let usage = usage::collection::collect(&target, runs, &roots, now, deadline);
        let requests =
            requests::analyze(&target, runs, &roots, now, deadline, ReadLimits::default());

        let mut used = Tokens::default();
        for row in &usage.rows {
            used.add(&row.tokens);
        }
        assert_eq!(used, requests.total.tokens, "{agent}: tokens");
        assert_eq!(requests.total.requests, 2, "{agent}: requests");
        let window = RunWindow::new(&target, runs, T0);
        let read = read_sessions(
            &roots,
            &window,
            &mut ParsedLogs::for_window(&window),
            deadline,
            ReadLimits::default(),
        );
        let entries: usize = read.sessions.iter().map(|s| s.responses.len()).sum();
        assert_eq!(entries, 2, "{agent}: responses read");
        assert_eq!(usage.sessions.len(), 1, "{agent}: sessions in usage");
        assert_eq!(requests.sessions.len(), 1, "{agent}: sessions in requests");
        assert_eq!(usage.sessions, requests.sessions, "{agent}: same session");
    }
}

#[test]
fn claude_and_copilot_report_the_one_hour_part_of_cache_writes() {
    let home = tempfile::tempdir().unwrap();
    let roots = Roots::from_homes(|agent| home.path().join(agent.name()));
    // One response written twice, with growing counts.
    let claude = |written: u64| {
        json!({"type": "assistant", "timestamp": iso(10), "requestId": "req", "isSidechain": false,
            "message": {"id": "m1", "model": "claude-test", "role": "assistant", "content": [],
                "usage": {"input_tokens": 1, "output_tokens": 1, "cache_creation_input_tokens": written + 5,
                    "cache_creation": {"ephemeral_5m_input_tokens": 5, "ephemeral_1h_input_tokens": written}}}})
        .to_string()
    };
    let copilot = |at: u64, model: &str, ttl: Option<u64>| {
        json!({"type": "session.usage_record", "timestamp": iso(at), "data": {"usage": {"model": model,
            "apiCallId": format!("a{at}"), "inputTokens": 100, "outputTokens": 1, "cacheWriteTokens": 40,
            "cacheTtlSeconds": ttl}}})
        .to_string()
    };
    for (file, lines) in [
        (
            roots.get(Agent::Claude).join("slug/s1.jsonl"),
            vec![claude(10), claude(30)],
        ),
        (
            roots.get(Agent::Copilot).join("cop1/events.jsonl"),
            vec![
                copilot(20, "claude-test", Some(3600)),
                copilot(21, "claude-test", Some(300)),
                copilot(22, "claude-test", None),
                copilot(23, "gpt-test", Some(3600)),
            ],
        ),
    ] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, lines.join("\n")).unwrap();
    }
    let target: Run = serde_json::from_value(json!({
        "id": RUN, "title": "t", "gates": [], "project": "/p", "stage": "build", "status": "running",
        "timeline": [{"at": T0, "stage": "build", "rework": null, "ticket": null}],
        "finished_at": T0 + 100_000, "sessions": ["s1", "cop1"],
    }))
    .unwrap();
    let window = RunWindow::new(&target, std::slice::from_ref(&target), T0);
    let read = read_sessions(
        &roots,
        &window,
        &mut ParsedLogs::for_window(&window),
        Instant::now() + Duration::from_secs(30),
        ReadLimits::default(),
    );
    let mut writes: Vec<_> = read
        .sessions
        .iter()
        .flat_map(|session| &session.responses)
        .map(|r| (r.ts - T0, r.tokens.cache_write, r.tokens.cache_write_1h))
        .collect();
    writes.sort_unstable();
    assert_eq!(
        writes,
        [
            (10_000, Some(35), Some(30)),
            (20_000, Some(40), Some(40)),
            (21_000, Some(40), None),
            (22_000, Some(40), None),
            (23_000, Some(40), None),
        ]
    );
}

#[test]
fn copilot_deduplicates_copied_usage_events_without_call_ids() {
    let home = tempfile::tempdir().unwrap();
    let roots = Roots::from_homes(|agent| home.path().join(agent.name()));
    let record = |id: Option<&str>| {
        json!({"type": "session.usage_record", "id": id, "timestamp": iso(10),
            "data": {"apiCallIdFromUsageId": true,
                "usage": {"model": "gpt-test", "inputTokens": 10, "outputTokens": 1}}})
        .to_string()
    };
    let copied = record(Some("event-1"));
    for (session, records) in [
        ("cop1", vec![copied.clone(), record(Some("event-2"))]),
        ("cop2", vec![copied, record(None)]),
    ] {
        let dir = roots.get(Agent::Copilot).join(session);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("events.jsonl"), records.join("\n")).unwrap();
    }
    let target: Run = serde_json::from_value(json!({
        "id": RUN, "title": "t", "gates": [], "project": "/p", "stage": "build", "status": "running",
        "timeline": [{"at": T0, "stage": "build", "rework": null, "ticket": null}],
        "finished_at": T0 + 100_000, "sessions": ["cop1", "cop2"],
    }))
    .unwrap();
    let window = RunWindow::new(&target, std::slice::from_ref(&target), T0);
    let read = read_sessions(
        &roots,
        &window,
        &mut ParsedLogs::for_window(&window),
        Instant::now() + Duration::from_secs(30),
        ReadLimits::default(),
    );
    let requests: usize = read
        .sessions
        .iter()
        .map(|session| session.responses.len())
        .sum();
    assert_eq!(
        requests, 3,
        "count the copied event once, the distinct event, and the record without either ID"
    );
    assert_eq!(
        read.notes.len(),
        1,
        "only the record without either ID needs a warning"
    );
    assert_eq!(
        read.notes[0].session.as_deref(),
        Some("cop2"),
        "only cop2 has a record without either ID"
    );
}

#[test]
fn copilot_claims_a_run_through_a_shell_variable_but_not_through_a_prompt() {
    let ids = HashSet::from([RUN]);
    let via_variable = json!({"type": "assistant.message", "timestamp": iso(1), "data": {"apiCallId": "c1", "content": "",
        "toolRequests": [{"toolCallId": "t1", "name": "bash",
            "arguments": {"command": format!("id={RUN} && jidoka run update $id define running")}}]}})
    .to_string();
    assert_eq!(
        copilot::copilot_claims(&via_variable, &ids),
        HashSet::from([RUN.to_string()])
    );
    let prompt_only =
        json!({"type": "user.message", "data": {"content": format!("Run: {RUN}")}}).to_string();
    assert!(copilot::copilot_claims(&prompt_only, &ids).is_empty());
}

#[test]
fn copilot_claims_a_run_through_the_coordinator_but_not_through_a_subagent() {
    let ids = HashSet::from([RUN]);
    let message = |call: &str| {
        json!({"type": "assistant.message", "timestamp": iso(1), "data": {"apiCallId": call, "content": "",
            "toolRequests": [{"toolCallId": format!("t-{call}"), "name": "bash",
                "arguments": {"command": format!("jidoka run update {RUN} --activity x")}}]}})
        .to_string()
    };
    let record = |call: &str, initiator: &str| {
        json!({"type": "session.usage_record", "timestamp": iso(2), "data": {"usage": {"apiCallId": call,
            "model": "gpt-5", "inputTokens": 10, "outputTokens": 1, "initiator": initiator}}})
        .to_string()
    };
    let subagent = [message("c1"), record("c1", "sub-agent")].join("\n");
    assert!(copilot::copilot_claims(&subagent, &ids).is_empty());
    let coordinator = [message("c1"), record("c1", "user")].join("\n");
    assert_eq!(
        copilot::copilot_claims(&coordinator, &ids),
        HashSet::from([RUN.to_string()])
    );
}

#[test]
fn copilot_matches_a_usage_record_to_its_message_through_the_usage_id() {
    let ids = HashSet::from([RUN]);
    let message = json!({"type": "assistant.message", "timestamp": iso(1), "data": {"apiCallId": "u1", "content": "",
        "toolRequests": [{"toolCallId": "t1", "name": "bash",
            "arguments": {"command": format!("jidoka run update {RUN} --activity x")}}]}})
    .to_string();
    let record = json!({"type": "session.usage_record", "timestamp": iso(2), "data": {"apiCallIdFromUsageId": true,
        "usage": {"accounting": {"usageId": "u1"}, "model": "gpt-5", "inputTokens": 10, "outputTokens": 1,
            "initiator": "sub-agent"}}})
    .to_string();
    assert!(
        copilot::copilot_claims(&[message, record].join("\n"), &ids).is_empty(),
        "the subagent's command must not claim the run"
    );
}

/// Reads the logs of `file`s under a fresh home for a run that recorded `session`, and returns the
/// session the reader found: its claims and, per response in time order, whether it is subagent usage.
fn read_recorded(files: &[(&str, Vec<String>)], session: &str) -> (HashSet<String>, Vec<bool>) {
    let home = tempfile::tempdir().unwrap();
    for (file, lines) in files {
        let path = home.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, lines.join("\n") + "\n").unwrap();
    }
    let roots = Roots::from_homes(|agent| home.path().join(agent.name()));
    let target: Run = serde_json::from_value(json!({
        "id": RUN, "title": "t", "gates": [], "project": "/p", "stage": "build", "status": "running",
        "timeline": [{"at": T0, "stage": "build", "rework": null, "ticket": null}],
        "finished_at": T0 + 100_000, "sessions": [session],
    }))
    .unwrap();
    let window = RunWindow::new(&target, std::slice::from_ref(&target), T0);
    let read = read_sessions(
        &roots,
        &window,
        &mut ParsedLogs::for_window(&window),
        Instant::now() + Duration::from_secs(30),
        ReadLimits::default(),
    );
    assert_eq!(read.sessions.len(), 1);
    let found = &read.sessions[0];
    (
        found.claims.clone(),
        found.responses.iter().map(|r| r.subagent).collect(),
    )
}

#[test]
fn a_claude_subagent_driving_the_run_is_not_subagent_usage_but_one_reading_it_is() {
    let line = |at: u64, id: &str, command: Option<String>| {
        let content = match command {
            Some(command) => {
                json!([{"type": "tool_use", "id": format!("t-{id}"), "name": "Bash", "input": {"command": command}}])
            }
            None => json!([{"type": "text", "text": "ok"}]),
        };
        json!({"type": "assistant", "timestamp": iso(at), "requestId": format!("req-{id}"), "isSidechain": true,
            "message": {"id": id, "model": "claude-test", "role": "assistant", "content": content,
                "usage": {"input_tokens": 10, "output_tokens": 5}}})
        .to_string()
    };
    let main =
        json!({"type": "user", "timestamp": iso(1), "message": {"role": "user", "content": "go"}})
            .to_string();
    let fixer = format!("jidoka run update {RUN} --finding-status F1=fixed");
    for (command, coordinator) in [(command(), true), (read_command(), false), (fixer, false)] {
        let (claims, subagent) = read_recorded(
            &[
                ("claude/projects/slug/s1.jsonl", vec![main.clone()]),
                (
                    "claude/projects/slug/s1/subagents/agent-a.jsonl",
                    vec![line(10, "a1", Some(command))],
                ),
                (
                    "claude/projects/slug/s1/subagents/agent-b.jsonl",
                    vec![line(20, "b1", None)],
                ),
            ],
            "s1",
        );
        assert_eq!(subagent, [!coordinator, true]);
        assert!(claims.is_empty());
    }
}

#[test]
fn a_codex_subagent_rollout_driving_the_run_is_not_subagent_usage_but_one_reading_it_is() {
    let rollout = |id: &str, at: u64, with_command: Option<String>| {
        let mut lines = vec![
            json!({"type": "session_meta", "timestamp": iso(0), "payload": {"id": id, "session_id": "cdx1",
                "thread_source": "subagent", "source": {"subagent": {"thread_spawn": {"parent_thread_id": "cdx1"}}}}})
            .to_string(),
            json!({"type": "turn_context", "timestamp": iso(0), "payload": {"model": "gpt-test", "turn_id": "turn-1"}}).to_string(),
        ];
        if let Some(command) = with_command {
            lines.push(command);
        }
        lines.push(json!({"type": "token_usage_record", "timestamp": iso(at), "payload": {"response_id": format!("r-{id}"),
            "turn_id": "turn-1", "usage": {"input_tokens": 10, "cached_input_tokens": 0, "output_tokens": 5}}}).to_string());
        lines
    };
    let snippet = |command: String| {
        json!({"type": "response_item", "timestamp": iso(9), "payload": {"type": "custom_tool_call",
            "name": "exec", "call_id": "c1", "input": format!("tools.exec_command({{cmd: \"{command}\"}})")}})
        .to_string()
    };
    let advance = format!("jidoka run advance {RUN}");
    for (call, coordinator) in [
        (snippet(command()), true),
        (snippet(read_command()), false),
        (codex_call(json!({"cmd": advance})), true),
    ] {
        let (claims, subagent) = read_recorded(
            &[
                (
                    "codex/sessions/2026/11/05/rollout-2026-11-05T10-00-00-sub-a.jsonl",
                    rollout("sub-a", 10, Some(call)),
                ),
                (
                    "codex/sessions/2026/11/05/rollout-2026-11-05T10-00-00-sub-b.jsonl",
                    rollout("sub-b", 20, None),
                ),
            ],
            "cdx1",
        );
        assert_eq!(subagent, [!coordinator, true]);
        assert!(claims.is_empty());
    }
}

#[test]
fn a_forked_codex_subagent_with_a_run_command_in_copied_history_stays_subagent_usage() {
    let (claims, subagent) = read_recorded(
        &[(
            "codex/sessions/2026/11/05/rollout-2026-11-05T10-00-00-sub-a.jsonl",
            vec![
                json!({"type": "session_meta", "timestamp": iso(0), "payload": {"id": "sub-a", "session_id": "cdx1",
                    "thread_source": "subagent", "source": {"subagent": {"thread_spawn": {"parent_thread_id": "cdx1"}}}}})
                .to_string(),
                // The parent's history, copied before the subagent's own turn starts.
                json!({"type": "response_item", "timestamp": iso(1), "payload": {"type": "custom_tool_call",
                    "name": "exec", "call_id": "c0", "input": format!("tools.exec_command({{cmd: \"{}\"}})", command())}})
                .to_string(),
                json!({"type": "event_msg", "timestamp": iso(2), "payload": {"type": "task_started"}}).to_string(),
                json!({"type": "turn_context", "timestamp": iso(2), "payload": {"model": "gpt-test", "turn_id": "turn-1"}}).to_string(),
                json!({"type": "response_item", "timestamp": iso(9), "payload": {"type": "custom_tool_call",
                    "name": "exec", "call_id": "c1", "input": "tools.exec_command({cmd: \"ls\"})"}})
                .to_string(),
                json!({"type": "token_usage_record", "timestamp": iso(10), "payload": {"response_id": "r-sub-a",
                    "turn_id": "turn-1", "usage": {"input_tokens": 10, "cached_input_tokens": 0, "output_tokens": 5}}})
                .to_string(),
            ],
        )],
        "cdx1",
    );
    assert_eq!(subagent, [true]);
    assert!(claims.is_empty());
}

#[test]
fn a_copilot_sub_agent_driving_the_run_is_not_subagent_usage_but_one_reading_it_is() {
    let message = |call: &str, command: &str| {
        json!({"type": "assistant.message", "timestamp": iso(1), "data": {"apiCallId": call, "content": "",
            "toolRequests": [{"toolCallId": format!("t-{call}"), "name": "bash", "arguments": {"command": command}}]}})
        .to_string()
    };
    let record = |at: u64, call: &str, agent: &str| {
        json!({"type": "session.usage_record", "timestamp": iso(at), "agentId": agent, "data": {"usage": {"apiCallId": call,
            "model": "gpt-test", "inputTokens": 10, "outputTokens": 1, "initiator": "sub-agent"}}})
        .to_string()
    };
    for (command, coordinator) in [(command(), true), (read_command(), false)] {
        let (claims, subagent) = read_recorded(
            &[(
                "copilot/session-state/cop1/events.jsonl",
                vec![
                    message("c1", &command),
                    record(10, "c1", "agent-a"),
                    // The same agent's later request names nothing, but it is still the coordinator's.
                    message("c2", "ls"),
                    record(20, "c2", "agent-a"),
                    message("c3", "ls"),
                    record(30, "c3", "agent-b"),
                ],
            )],
            "cop1",
        );
        assert_eq!(subagent, [!coordinator, !coordinator, true]);
        assert!(claims.is_empty());
    }
}

#[test]
fn a_recorded_absolute_agent_home_wins_and_relative_or_unknown_ones_are_ignored() {
    let own = tempfile::tempdir().unwrap();
    let recorded = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(own.path(), &|_| None);
    let mut target: Run = serde_json::from_value(json!({
        "id": RUN, "title": "t", "gates": [], "project": "/p", "stage": "build", "status": "running",
        "timeline": [], "sessions": [],
    }))
    .unwrap();
    target.agent_homes.extend([
        (
            "codex".to_string(),
            recorded.path().to_str().unwrap().to_string(),
        ),
        ("claude".to_string(), "relative/claude".to_string()),
        (
            "gemini".to_string(),
            recorded.path().to_str().unwrap().to_string(),
        ),
    ]);
    let for_run = roots.for_run(&target);
    assert_eq!(for_run.get(Agent::Codex), recorded.path().join("sessions"));
    assert_eq!(
        for_run.get(Agent::Claude),
        own.path().join(".claude").join("projects")
    );
    assert_eq!(
        for_run.get(Agent::Copilot),
        own.path().join(".copilot").join("session-state")
    );
}

const ROLLOUT: &str = "codex/sessions/2026/11/05/rollout-2026-11-05T10-00-00-cdx1.jsonl";

fn zstd(lines: &[String]) -> Vec<u8> {
    let text = lines.join("\n") + "\n";
    compress_to_vec(text.as_bytes(), CompressionLevel::Fastest)
}

/// A small frame that decompresses to `len` spaces: RLE blocks of at most 128 KiB.
fn zstd_of_spaces(len: usize) -> Vec<u8> {
    const BLOCK: usize = 128 * 1024;
    // Magic number, a descriptor without size or checksum, and a 128 KiB window.
    let mut frame = vec![0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x38];
    let mut left = len;
    while left > 0 {
        let size = left.min(BLOCK);
        left -= size;
        let header = (size << 3) | (1 << 1) | usize::from(left == 0);
        frame.extend_from_slice(&header.to_le_bytes()[..3]);
        frame.push(b' ');
    }
    frame
}

/// Everything read from a Codex home holding these files, with `recorded` as the run's sessions.
fn read_codex_files(files: &[(String, Vec<u8>)], recorded: &[&str]) -> ReadResult {
    let home = tempfile::tempdir().unwrap();
    for (file, content) in files {
        let path = home.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let roots = Roots::from_homes(|agent| home.path().join(agent.name()));
    let target: Run = serde_json::from_value(json!({
        "id": RUN, "title": "t", "gates": [], "project": "/p", "stage": "build", "status": "running",
        "timeline": [{"at": T0, "stage": "build", "rework": null, "ticket": null}],
        "finished_at": T0 + 100_000, "sessions": recorded,
    }))
    .unwrap();
    let window = RunWindow::new(&target, std::slice::from_ref(&target), T0);
    read_sessions(
        &roots,
        &window,
        &mut ParsedLogs::for_window(&window),
        Instant::now() + Duration::from_secs(30),
        ReadLimits::default(),
    )
}

#[test]
fn a_compressed_codex_rollout_reads_like_the_plain_one_and_the_plain_one_wins() {
    let mut lines = codex_log();
    lines.push(
        json!({"type": "response_item", "timestamp": iso(25), "payload": {"type": "function_call",
            "call_id": "c2", "arguments": "{\"cmd\":\"cat skills/rust/SKILL.md\"}"}})
        .to_string(),
    );
    lines.push(json!({"type": "compacted", "timestamp": iso(30), "payload": {}}).to_string());
    let plain = (ROLLOUT.to_string(), (lines.join("\n") + "\n").into_bytes());
    let compressed = (format!("{ROLLOUT}.zst"), zstd(&lines));
    // A stale twin with less in it: reading it instead of the plain file would show.
    let older = (format!("{ROLLOUT}.zst"), zstd(&lines[..4]));
    let sessions = |files: &[(String, Vec<u8>)]| {
        let read = read_codex_files(files, &[]);
        assert!(read.notes.is_empty(), "{:?}", read.notes);
        format!("{:?}", read.sessions)
    };

    let expected = sessions(std::slice::from_ref(&plain));
    assert!(expected.contains("rust") && expected.contains("Compaction"));
    assert_eq!(sessions(&[compressed]), expected);
    assert_eq!(sessions(&[plain, older]), expected);
}

#[test]
fn an_unusable_compressed_rollout_is_noted_for_the_session_its_name_records() {
    let whole = zstd(&codex_log());
    let mut followed = whole.clone();
    followed.extend_from_slice(b"more");
    let over_limit = usize::try_from(MAX_FILE_BYTES).unwrap() + 1;
    // A complete, empty frame declaring a 128 MiB window: only the window makes it unusable.
    let wide_window = vec![0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x88, 0x01, 0x00, 0x00];
    let name = |id: &str| format!("{}.zst", ROLLOUT.replace("cdx1", id));
    let read = read_codex_files(
        &[
            (name("cdx1"), whole.clone()),
            (name("cut"), whole[..whole.len() - 1].to_vec()),
            (name("followed"), followed),
            (name("huge"), zstd_of_spaces(over_limit)),
            (name("limit"), zstd_of_spaces(over_limit - 1)),
            (name("window"), wide_window),
        ],
        &["cut", "followed", "huge", "limit", "window"],
    );

    let ids: Vec<&str> = read.sessions.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["cdx1"]);
    let notes: Vec<(&str, &str)> = read
        .notes
        .iter()
        .map(|n| (n.session.as_deref().unwrap_or_default(), n.text.as_str()))
        .collect();
    assert_eq!(notes.len(), 4, "{notes:?}");
    for (session, expected) in [
        ("cut", "could not be read"),
        ("followed", "could not be read"),
        ("huge", "larger than 64 MiB"),
        ("window", "window_size is too big"),
    ] {
        assert!(
            notes
                .iter()
                .any(|(s, t)| *s == session && t.contains(expected)),
            "{session}: {notes:?}"
        );
    }
}

#[test]
fn every_agent_has_exactly_one_log_reader() {
    for agent in Agent::ALL {
        let readers = READERS
            .iter()
            .filter(|reader| reader.agent() == agent)
            .count();
        assert_eq!(readers, 1, "{} needs exactly one log reader", agent.name());
    }
}

#[test]
fn powershell_calls_claim_and_attribute_like_bash_calls() {
    let claude = |sidechain: bool, command: &str| {
        json!({"type": "assistant", "timestamp": iso(10), "requestId": "req-1", "isSidechain": sidechain,
            "message": {"id": "m1", "model": "claude-test", "role": "assistant",
                "content": [{"type": "tool_use", "id": "t1", "name": "PowerShell", "input": {"command": command}}],
                "usage": {"input_tokens": 10, "output_tokens": 5}}})
        .to_string()
    };
    let call = format!("$id = '{RUN}'; & \"C:\\Program Files\\jidoka\\jidoka.exe\" run update $id");
    let claimed = HashSet::from([RUN.to_string()]);

    let (claims, _) = read_recorded(
        &[("claude/projects/slug/s1.jsonl", vec![claude(false, &call)])],
        "s1",
    );
    assert_eq!(claims, claimed);
    let (claims, subagent) = read_recorded(
        &[
            ("claude/projects/slug/s1.jsonl", Vec::new()),
            (
                "claude/projects/slug/s1/subagents/agent-a.jsonl",
                vec![claude(true, &call)],
            ),
        ],
        "s1",
    );
    assert_eq!(subagent, [false], "a driving subagent is the coordinator");
    assert!(claims.is_empty());

    let copilot = json!({"type": "assistant.message", "timestamp": iso(1), "data": {"apiCallId": "c1", "content": "",
        "toolRequests": [{"toolCallId": "t1", "name": "powershell", "arguments": {"command": call}}]}})
    .to_string();
    assert_eq!(
        copilot::copilot_claims(&copilot, &HashSet::from([RUN])),
        claimed
    );
}

// Rollout lines for the shell tests.

fn codex_world(environments: serde_json::Value) -> String {
    json!({"type": "world_state", "payload": {"state": {"environments": {"environments": environments}}}})
        .to_string()
}

fn codex_session(shell: &str) -> String {
    codex_world(json!({"local": {"shell": shell}}))
}

fn codex_message(role: &str, text: &str) -> String {
    json!({"type": "response_item", "payload": {"type": "message", "role": role,
        "content": [{"type": "input_text", "text": text}]}})
    .to_string()
}

fn codex_environment(shell: &str) -> String {
    let text = format!("<environment_context>\n  <shell>{shell}</shell>\n</environment_context>");
    codex_message("user", &text)
}

fn codex_snippet(input: String) -> String {
    json!({"type": "response_item", "payload": {"type": "custom_tool_call", "name": "exec",
        "call_id": "c1", "input": input}})
    .to_string()
}

fn codex_call(arguments: serde_json::Value) -> String {
    json!({"type": "response_item", "payload": {"type": "function_call", "name": "exec_command",
        "call_id": "c1", "arguments": arguments.to_string()}})
    .to_string()
}

fn codex_local_shell(argv: &[&str]) -> String {
    json!({"type": "response_item", "payload": {"type": "local_shell_call", "call_id": "c1",
        "action": {"type": "exec", "command": argv}}})
    .to_string()
}

fn codex_execution(program: &str, script: &str) -> String {
    json!({"type": "event_msg", "payload": {"type": "item_completed", "item": {"type": "CommandExecution",
        "command": [program, "-NoProfile", "-Command", script]}}})
    .to_string()
}

#[test]
fn codex_commands_claim_when_read_with_the_shell_the_log_names() {
    // PowerShell only: a Bash reading claims nothing with either form.
    let variable = format!("$id = '{RUN}'; jidoka run update $id");
    let quoted = format!("& 'C:\\Program Files\\jidoka\\jidoka.exe' run update {RUN}");
    let prefixed = format!(
        "try {{ [Console]::OutputEncoding=[System.Text.Encoding]::UTF8 }} catch {{}}\n{variable}"
    );
    let literal = |text: &str| serde_json::to_string(text).unwrap();
    let update = format!("jidoka run update {RUN}");
    let call = || {
        codex_snippet(format!(
            "tools.exec_command({{cmd: {}}})",
            literal(&variable)
        ))
    };
    let shell_first = |shell: &str| {
        codex_snippet(format!(
            "tools.exec_command({{shell: {}, cmd: {}}})",
            literal(shell),
            literal(&variable)
        ))
    };
    let shell_last = |shell: &str| {
        codex_snippet(format!(
            "tools.exec_command({{cmd: {}, shell: {}}})",
            literal(&variable),
            literal(shell)
        ))
    };
    let pwsh = r"C:\Program Files\PowerShell\7\pwsh.exe";
    let windows = r"C:\Windows\System32\WindowsPowerShell\v1.0\PowerShell.EXE";

    let claiming = [
        vec![codex_session("powershell"), call()],
        vec![
            codex_environment("powershell"),
            codex_snippet(format!("tools.exec_command({{cmd: {}}})", literal(&quoted))),
        ],
        vec![
            codex_session("powershell"),
            codex_call(json!({"cmd": quoted})),
        ],
        vec![codex_execution(pwsh, &prefixed)],
        vec![codex_execution(windows, &prefixed)],
        vec![codex_call(json!({"command": [pwsh, "-Command", variable]}))],
        vec![codex_session("bash"), shell_first("pwsh")],
        vec![codex_session("bash"), shell_last(windows)],
        vec![codex_call(json!({"cmd": variable, "shell": "pwsh"}))],
        vec![codex_call(
            json!({"command": ["bash", "-lc", format!("jidoka run update {RUN}")]}),
        )],
        vec![codex_call(
            json!({"command": ["cmd.exe", "/C", format!("jidoka run update {RUN}")]}),
        )],
        vec![codex_local_shell(&["bash", "-ic", &update])],
        vec![codex_local_shell(&["dash", "-c", &update])],
        vec![
            codex_session("powershell"),
            codex_world(json!({"local": {"cwd": "/p"}})),
            json!({"type": "world_state", "payload": {"state": {}}}).to_string(),
            call(),
        ],
    ];
    let not_claiming = [
        vec![call()],
        vec![codex_call(json!({"cmd": quoted}))],
        vec![codex_session("bash"), call()],
        vec![codex_environment("cmd"), call()],
        vec![codex_session("powershell"), codex_session("bash"), call()],
        vec![
            codex_world(json!({"a": {"shell": "powershell"}, "b": {"shell": "bash"}})),
            call(),
        ],
        vec![codex_session("powershell"), shell_first("/bin/bash")],
        vec![codex_session("powershell"), shell_last("bash")],
        vec![
            codex_session("powershell"),
            codex_call(json!({"cmd": variable, "shell": "bash"})),
        ],
        vec![codex_session("powershell"), codex_execution("/bin/bash", &variable)],
        vec![
            codex_message("user", "what is <shell>powershell</shell>?"),
            json!({"type": "response_item", "payload": {"type": "function_call_output", "call_id": "c0",
                "output": "<environment_context><shell>powershell</shell></environment_context>"}})
            .to_string(),
            call(),
        ],
    ];
    let ids = HashSet::from([RUN]);
    for (lines, claims) in claiming
        .iter()
        .map(|lines| (lines, true))
        .chain(not_claiming.iter().map(|lines| (lines, false)))
    {
        let log = lines.join("\n");
        assert_eq!(!codex::codex_claims(&log, &ids).is_empty(), claims, "{log}");
    }
}

/// A session of each agent with a coordinator response at each of `main` and a subagent response at 20 s
/// and at 220 s; the last one updates run `driven`.
fn sessions_with_subagents(main: &[u64], driven: &str) -> Vec<(&'static str, Vec<String>)> {
    let update = format!("jidoka run update {driven} build running");
    let claude = |at: u64, command: &str| {
        json!({"type": "assistant", "timestamp": iso(at), "requestId": format!("req-{at}"),
            "message": {"id": format!("m{at}"), "model": "claude-test", "role": "assistant",
                "content": [{"type": "tool_use", "id": format!("t{at}"), "name": "Bash", "input": {"command": command}}],
                "usage": {"input_tokens": 10, "output_tokens": 5}}})
        .to_string()
    };
    let codex_meta = |id: &str| {
        vec![
            json!({"type": "session_meta", "timestamp": iso(0), "payload": {"id": id, "session_id": "cdx1"}}).to_string(),
            json!({"type": "turn_context", "timestamp": iso(0), "payload": {"model": "gpt-test", "turn_id": "turn-1"}}).to_string(),
        ]
    };
    let codex = |at: u64, command: &str| {
        [
            codex_call(json!({"cmd": command})),
            json!({"type": "token_usage_record", "timestamp": iso(at), "payload": {"response_id": format!("r{at}"),
                "turn_id": "turn-1", "usage": {"input_tokens": 10, "output_tokens": 5}}}).to_string(),
        ]
    };
    let copilot = |at: u64, command: &str, agent: Option<&str>| {
        let initiator = if agent.is_some() {
            "sub-agent"
        } else {
            "agent"
        };
        [
            json!({"type": "assistant.message", "timestamp": iso(at), "data": {"apiCallId": format!("a{at}"), "content": "",
                "toolRequests": [{"toolCallId": format!("t{at}"), "name": "bash", "arguments": {"command": command}}]}})
            .to_string(),
            json!({"type": "session.usage_record", "timestamp": iso(at), "agentId": agent, "data": {"usage": {
                "apiCallId": format!("a{at}"), "model": "gpt-test", "inputTokens": 10, "outputTokens": 5,
                "initiator": initiator}}})
            .to_string(),
        ]
    };
    let subagent = [(20, "ls"), (220, update.as_str())];

    let mut codex_main = codex_meta("cdx1");
    codex_main.extend(main.iter().flat_map(|at| codex(*at, "ls")));
    let mut codex_sub = codex_meta("sub-a");
    codex_sub.extend(
        subagent
            .iter()
            .flat_map(|(at, command)| codex(*at, command)),
    );
    let mut copilot_log: Vec<String> = main
        .iter()
        .flat_map(|at| copilot(*at, "ls", None))
        .collect();
    copilot_log.extend(
        subagent
            .iter()
            .flat_map(|(at, command)| copilot(*at, command, Some("agent-a"))),
    );
    vec![
        (
            "claude/projects/slug/s1.jsonl",
            main.iter().map(|at| claude(*at, "ls")).collect(),
        ),
        (
            "claude/projects/slug/s1/subagents/agent-a.jsonl",
            subagent
                .iter()
                .map(|(at, command)| claude(*at, command))
                .collect(),
        ),
        (ROLLOUT, codex_main),
        (
            "codex/sessions/2026/11/05/rollout-2026-11-05T10-00-20-sub-a.jsonl",
            codex_sub,
        ),
        ("copilot/session-state/cop1/events.jsonl", copilot_log),
    ]
}

#[test]
fn pooled_runs_read_each_log_once_and_get_the_requests_they_get_alone() {
    let home = tempfile::tempdir().unwrap();
    let other_home = tempfile::tempdir().unwrap();
    let later = "1793872800000000002";
    let write_log = |path: PathBuf, lines: &[String]| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, lines.join("\n") + "\n").unwrap();
    };
    let logs = sessions_with_subagents(&[10, 60, 210], later);
    for (file, lines) in &logs {
        write_log(home.path().join(file), lines);
    }
    // A log that no run claims, and one in the Claude home that a run recorded.
    write_log(
        home.path().join("claude/projects/slug/unclaimed.jsonl"),
        &claude_log()[1..],
    );
    write_log(
        other_home.path().join("projects/slug/s2.jsonl"),
        &claude_log(),
    );
    let run = |id: &str, start: u64, end: u64, sessions: &[&str]| -> Run {
        serde_json::from_value(json!({
            "id": id, "title": "t", "gates": [], "project": "/p", "stage": "finish", "status": "done",
            "timeline": [{"at": T0 + start * 1000, "stage": "build"}],
            "finished_at": T0 + end * 1000, "sessions": sessions,
            "usage": {"status": "tracked", "collected_at": 0},
        }))
        .unwrap()
    };
    let shared = ["s1", "cdx1", "cop1"];
    let mut elsewhere = run(RUN, 0, 30, &["s2"]);
    elsewhere.agent_homes.insert(
        "claude".to_string(),
        other_home.path().to_str().unwrap().to_string(),
    );
    let runs = [
        elsewhere,
        run(later, 200, 300, &shared),
        run("1793872800000000003", 0, 100, &shared),
        // Overlaps the run before it, so the responses at 60 s are ambiguous.
        run("1793872800000000004", 50, 100, &shared),
    ];
    let roots = Roots::from_homes(|agent| home.path().join(agent.name()));
    let (now, deadline) = (T0 + 1_000_000, Instant::now() + Duration::from_secs(30));
    let limits = ReadLimits::default();

    let mut shared_logs = ParsedLogs::shared_by(&runs);
    let results: Vec<_> = runs
        .iter()
        .map(|run| {
            let alone = requests::analyze(run, &runs, &roots, now, deadline, limits);
            let logs = Some(&mut shared_logs);
            let scan = session_attribution::scan(run, &runs, &roots, logs, deadline, limits);
            let pooled = requests::analyze_scan(run, scan, now);
            assert_eq!(pooled, alone);
            (
                pooled.total.requests,
                pooled.subagents.requests,
                pooled.ambiguous.requests,
            )
        })
        .collect();
    // Per agent: the subagent is the later run's own coordinator, but only a subagent for the earlier run.
    assert_eq!(results, [(2, 0, 0), (6, 0, 0), (6, 3, 3), (0, 0, 3)]);

    // A reused log still counts for the limits of each run's own reading.
    for limits in [
        ReadLimits { files: 2, ..limits },
        ReadLimits { bytes: 1, ..limits },
    ] {
        let mut shared_logs = ParsedLogs::shared_by(&runs);
        for run in &runs[1..] {
            let alone = requests::analyze(run, &runs, &roots, now, deadline, limits);
            let logs = Some(&mut shared_logs);
            let scan = session_attribution::scan(run, &runs, &roots, logs, deadline, limits);
            assert_eq!(requests::analyze_scan(run, scan, now), alone);
            let cut_short = |note: &String| note.contains("stopped at its limit");
            assert!(alone.notes.iter().any(cut_short), "{alone:?}");
        }
    }

    FILES_READ.take();
    let options = usage::requests_pool::PoolOptions::default();
    let pooled = usage::requests_pool::pool(&runs, &roots, now, deadline, limits, &options);
    assert_eq!(pooled.total.requests, 14);
    let mut read = FILES_READ.take();
    let files = read.len();
    read.sort();
    read.dedup();
    assert_eq!(files, read.len(), "a log was read twice");
    assert_eq!(files, logs.len() + 2);
}
