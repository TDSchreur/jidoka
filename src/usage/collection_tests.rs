//! Fixture-based tests: small log files written to a temporary folder, in the three agents' formats.
//! Nothing here reads a real user's logs or needs an agent installed.
#![expect(clippy::too_many_arguments, reason = "tests walk whole scenarios")]
#![expect(clippy::too_many_lines, reason = "tests walk whole scenarios")]

use super::*;
use crate::{
    run::{Run, Stage},
    timestamps,
};
use serde_json::json;
use std::{fs, time::Duration};
use tempfile::TempDir;

/// 2026-11-05T10:00:00Z.
const T0: u64 = 1_793_872_800_000;
const RUN_A: &str = "1793872800000000001";
const RUN_B: &str = "1793872800000000002";

fn iso(offset_seconds: u64) -> String {
    timestamps::iso(T0 + offset_seconds * 1000)
}

fn run(
    id: &str,
    marks: &[(u64, &str, Option<u32>, Option<&str>)],
    finished: Option<u64>,
    sessions: &[&str],
) -> Run {
    let timeline: Vec<_> = marks
        .iter()
        .map(|(at, stage, rework, ticket)| json!({"at": T0 + at * 1000, "stage": stage, "rework": rework, "ticket": ticket}))
        .collect();
    serde_json::from_value(json!({
        "id": id, "title": "t", "gates": [], "project": "/p", "stage": "build", "status": "running",
        "timeline": timeline, "finished_at": finished.map(|s| T0 + s * 1000), "sessions": sessions,
        "tickets": [{"reference": "t1", "title": "One", "status": "done"}, {"reference": "t2", "title": "Two", "status": "pending"}]
    }))
    .unwrap()
}

/// A run that goes define, build on ticket t1, build on ticket t2, build with no ticket, check.
fn full_run(id: &str) -> Run {
    run(
        id,
        &[
            (0, "define", None, None),
            (100, "build", None, Some("t1")),
            (200, "build", None, Some("t2")),
            (300, "build", None, None),
            (400, "check", None, None),
        ],
        Some(500),
        &[],
    )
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
    fn write(&self, relative: &str, lines: &[String]) {
        let path = self.dir.path().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, lines.join("\n") + "\n").unwrap();
    }
    fn collect(&self, target: &Run, runs: &[Run]) -> Usage {
        collect(
            target,
            runs,
            &self.roots(),
            T0 + 10_000_000,
            Instant::now() + Duration::from_secs(30),
        )
    }
}

// --- fixture lines ----------------------------------------------------------------------------------

#[expect(
    clippy::too_many_arguments,
    reason = "a fixture line: every field is its own argument"
)]
fn claude_line(
    session: &str,
    at: u64,
    message: &str,
    request: &str,
    model: &str,
    usage: (u64, u64, u64, u64),
    thinking: u64,
    sidechain: bool,
) -> String {
    json!({
        "type": "assistant", "timestamp": iso(at), "sessionId": session, "requestId": request, "isSidechain": sidechain,
        "message": {"id": message, "model": model, "role": "assistant", "content": [{"type": "text", "text": "SECRET conversation text"}],
            "usage": {"input_tokens": usage.0, "cache_read_input_tokens": usage.1, "cache_creation_input_tokens": usage.2,
                      "output_tokens": usage.3, "output_tokens_details": {"thinking_tokens": thinking}}}
    })
    .to_string()
}

/// A Copilot message whose bash call runs a command that names the run.
fn copilot_mention(run_id: &str) -> String {
    json!({"type": "assistant.message", "timestamp": iso(0), "data": {"apiCallId": "m", "content": "", "toolRequests": [
        {"toolCallId": "t", "name": "bash", "arguments": {"command": format!("jidoka run update {run_id} build running")}}]}})
    .to_string()
}

/// A virtual line, a command run from inside a script tool: it claims the run and is no response.
fn mention(run_id: &str) -> String {
    json!({"type": "assistant", "isVirtual": true, "timestamp": iso(0), "message": {"model": "<synthetic>",
        "content": [{"type": "tool_use", "name": "Bash", "input": {"command": format!("jidoka run update {run_id} build running --activity SECRET prompt")}}],
        "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0}}})
    .to_string()
}

/// A Claude Code response line that also records the reasoning effort of its turn.
fn with_effort(line: String, effort: &str) -> String {
    let mut value: serde_json::Value = serde_json::from_str(&line).unwrap();
    value["effort"] = json!(effort);
    value.to_string()
}

/// A `session_meta` line as Codex 0.167 writes it: a subagent rollout names its root session and the
/// `thread_spawn` that created it.
fn codex_meta_line(id: &str, root: Option<&str>) -> String {
    let mut payload = json!({"id": id, "session_id": id, "source": "cli", "thread_source": "user"});
    if let Some(root) = root {
        payload["session_id"] = json!(root);
        payload["thread_source"] = json!("subagent");
        payload["source"] = json!({"subagent": {"thread_spawn": {"parent_thread_id": root, "depth": 1,
            "agent_path": "/root/reviewer", "agent_nickname": "Rev", "agent_role": "reviewer"}}});
    }
    json!({"type": "session_meta", "timestamp": iso(0), "payload": payload}).to_string()
}

/// A command the agent ran, as Codex writes an executed command.
fn codex_command_line(script: &str, output: &str) -> String {
    json!({"type": "event_msg", "timestamp": iso(0), "payload": {"type": "item_completed", "item": {
        "type": "CommandExecution", "command": ["/usr/bin/bash", "-lc", script],
        "parsed_cmd": [{"type": "unknown", "cmd": script}], "aggregated_output": output}}})
    .to_string()
}

fn codex_command(run_id: &str) -> String {
    codex_command_line(&format!("jidoka run update {run_id} build running"), "")
}

fn codex_context(model: &str) -> String {
    json!({"type": "turn_context", "timestamp": iso(0), "payload": {"model": model, "turn_id": "turn-1"}}).to_string()
}

fn codex_usage(
    at: u64,
    response: &str,
    input: u64,
    cached: u64,
    written: u64,
    output: u64,
    reasoning: u64,
) -> String {
    json!({"type": "token_usage_record", "timestamp": iso(at), "payload": {"response_id": response, "turn_id": "turn-1",
        "usage": {"input_tokens": input, "cached_input_tokens": cached, "cache_write_input_tokens": written,
                  "output_tokens": output, "reasoning_output_tokens": reasoning, "total_tokens": input + output}}})
    .to_string()
}

#[expect(
    clippy::too_many_arguments,
    reason = "a fixture line: every field is its own argument"
)]
fn copilot_usage(
    at: u64,
    call: &str,
    model: &str,
    input: u64,
    read: u64,
    write: u64,
    output: u64,
    sub: bool,
) -> String {
    json!({"type": "session.usage_record", "timestamp": iso(at), "data": {"usage": {"model": model, "apiCallId": call,
        "inputTokens": input, "cacheReadTokens": read, "cacheWriteTokens": write, "outputTokens": output,
        "reasoningTokens": 3, "reasoningEffort": "medium", "cacheDetailsReported": true,
        "initiator": if sub {"sub-agent"} else {"agent"}}}})
    .to_string()
}

fn rows_of(usage: &Usage, stage: Stage) -> Vec<&UsageRow> {
    usage.rows.iter().filter(|row| row.stage == stage).collect()
}

// --- the three formats ------------------------------------------------------------------------------

#[test]
fn claude_usage_is_normalised_deduplicated_and_subagents_are_counted_once() {
    let world = World::new();
    let target = full_run(RUN_A);
    // The same response is written twice (once per content block); the parent also lists the subagent's
    // call, and the subagent's own transcript holds it again.
    world.write(
        "claude/projects/-work/S1.jsonl",
        &[
            mention(RUN_A),
            claude_line(
                "S1",
                10,
                "m1",
                "r1",
                "claude-opus-test",
                (10, 100, 20, 5),
                2,
                false,
            ),
            claude_line(
                "S1",
                10,
                "m1",
                "r1",
                "claude-opus-test",
                (10, 100, 20, 5),
                2,
                false,
            ),
            claude_line(
                "S1",
                20,
                "m2",
                "r2",
                "claude-sonnet-test",
                (1, 0, 0, 7),
                0,
                false,
            ),
            claude_line(
                "S1",
                30,
                "m3",
                "r3",
                "claude-opus-test",
                (3, 50, 0, 4),
                0,
                true,
            ),
        ],
    );
    world.write(
        "claude/projects/-work/S1/subagents/agent-a.jsonl",
        &[
            claude_line(
                "S1",
                30,
                "m3",
                "r3",
                "claude-opus-test",
                (3, 50, 0, 4),
                0,
                true,
            ),
            claude_line(
                "S1",
                31,
                "m4",
                "r4",
                "claude-opus-test",
                (2, 10, 0, 6),
                0,
                true,
            ),
        ],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(
        usage.status,
        UsageStatus::Partial,
        "build and check have no data"
    );
    assert_eq!(usage.sessions, ["S1"]);
    let define = rows_of(&usage, Stage::Define);
    assert_eq!(define.len(), 2, "one row per model");
    let opus = define
        .iter()
        .find(|r| r.model == "claude-opus-test")
        .unwrap();
    // 10 + 3 + 2 input, 100 + 50 + 10 cache read, 20 cache write, 5 + 4 + 6 output; each response once.
    assert_eq!(
        opus.tokens,
        Tokens {
            input: Some(15),
            cache_read: Some(160),
            cache_write: Some(20),
            cache_write_1h: None,
            output: Some(15),
            reasoning: Some(2)
        }
    );
    assert_eq!(opus.tokens.fresh(), Some(15 + 20 + 15));
    // The subagent share is part of the total, not added to it.
    assert_eq!(opus.subagents.input, Some(5));
    assert_eq!(opus.subagents.output, Some(10));
    let sonnet = define
        .iter()
        .find(|r| r.model == "claude-sonnet-test")
        .unwrap();
    assert_eq!(sonnet.tokens.cache_read, Some(0));
    assert_eq!(usage.no_data, [Stage::Build, Stage::Check]);
}

#[test]
fn claude_efforts_are_kept_per_model_and_a_subagent_keeps_its_own() {
    let world = World::new();
    let target = full_run(RUN_A);
    let line = |at: u64, id: &str, model: &str, sidechain: bool| {
        claude_line("S1", at, id, id, model, (10, 0, 0, 5), 0, sidechain)
    };
    world.write(
        "claude/projects/-work/S1.jsonl",
        &[
            mention(RUN_A),
            with_effort(line(10, "m1", "claude-sonnet-test", false), "medium"),
            with_effort(line(11, "m2", "claude-sonnet-test", false), "high"),
            // No effort in this response: nothing is guessed.
            line(12, "m3", "claude-haiku-test", false),
            // An effort that is not plain text is dropped, not shown.
            with_effort(line(13, "m4", "claude-fable-test", false), "hi\u{1b}[2Jgh"),
        ],
    );
    world.write(
        "claude/projects/-work/S1/subagents/agent-a.jsonl",
        &[with_effort(
            line(14, "m5", "claude-opus-test", true),
            "xhigh",
        )],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    let rows = rows_of(&usage, Stage::Define);
    let efforts = |model: &str| {
        rows.iter()
            .find(|r| r.model == model)
            .unwrap()
            .efforts
            .iter()
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(efforts("claude-sonnet-test"), ["high", "medium"]);
    assert_eq!(efforts("claude-opus-test"), ["xhigh"]);
    assert!(efforts("claude-haiku-test").is_empty());
    assert!(efforts("claude-fable-test").is_empty());
}

#[test]
fn codex_cached_input_moves_to_cache_read_and_reasoning_stays_inside_output() {
    let world = World::new();
    let target = full_run(RUN_A);
    world.write(
        "codex/sessions/2026/11/05/rollout-2026-11-05T10-00-00-abc.jsonl",
        &[
            codex_meta_line("root-1", None),
            codex_context("gpt-test"),
            codex_command(RUN_A),
            codex_usage(10, "resp-1", 1000, 600, 100, 50, 20),
            codex_usage(10, "resp-1", 1000, 600, 100, 50, 20),
            codex_usage(20, "resp-2", 200, 0, 0, 10, 0),
        ],
    );
    // A subagent's rollout names the run only through its root session.
    world.write(
        "codex/sessions/2026/11/05/rollout-2026-11-05T10-00-30-def.jsonl",
        &[
            codex_meta_line("sub-1", Some("root-1")),
            codex_context("gpt-sub"),
            codex_usage(30, "resp-3", 90, 40, 0, 9, 0),
        ],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    let rows = rows_of(&usage, Stage::Define);
    let main = rows.iter().find(|r| r.model == "gpt-test").unwrap();
    // 1000 input includes 600 cached and 100 written: 300 fresh input.
    assert_eq!(main.tokens.input, Some(300 + 200));
    assert_eq!(main.tokens.cache_read, Some(600));
    assert_eq!(main.tokens.cache_write, Some(100));
    assert_eq!(main.tokens.output, Some(60));
    assert_eq!(
        main.tokens.reasoning,
        Some(20),
        "reasoning is reported inside output"
    );
    assert_eq!(main.tokens.fresh(), Some(500 + 100 + 60));
    let sub = rows.iter().find(|r| r.model == "gpt-sub").unwrap();
    assert_eq!(sub.tokens.input, Some(50));
    assert_eq!(
        sub.subagents.output,
        Some(9),
        "a subagent rollout is counted, flagged as a subagent"
    );
    assert_eq!(usage.sessions, ["root-1"]);
}

#[test]
fn copilot_cache_reads_and_writes_are_taken_out_of_input() {
    let world = World::new();
    let target = full_run(RUN_A);
    world.write(
        "copilot/session-state/cop-session-1/events.jsonl",
        &[
            copilot_mention(RUN_A),
            copilot_usage(10, "call-1", "gpt-copilot", 1000, 700, 100, 40, false),
            copilot_usage(10, "call-1", "gpt-copilot", 1000, 700, 100, 40, false),
            copilot_usage(20, "call-2", "gpt-copilot", 50, 0, 0, 5, true),
        ],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    let row = &rows_of(&usage, Stage::Define)[0];
    assert_eq!(row.tokens.input, Some(200 + 50));
    assert_eq!(row.tokens.cache_read, Some(700));
    assert_eq!(row.tokens.cache_write, Some(100));
    assert_eq!(row.tokens.output, Some(45));
    assert_eq!(row.subagents.output, Some(5));
}

// --- work carried over into a later stage -----------------------------------------------------------

/// The `(subagent output, carried-over output)` of `model` in `stage`.
fn carried(usage: &Usage, stage: Stage, model: &str) -> (Option<u64>, Option<u64>) {
    let row = rows_of(usage, stage)
        .into_iter()
        .find(|row| row.model == model)
        .unwrap();
    (row.subagents.output, row.carried_over.output)
}

#[test]
fn claude_subagent_work_is_carried_over_until_the_coordinator_prompts_again() {
    let world = World::new();
    let target = full_run(RUN_A);
    let line = |at: u64, id: &str, model: &str, output: u64| {
        claude_line("S1", at, id, id, model, (1, 0, 0, output), 0, true)
    };
    let prompt = |at: u64| {
        json!({"type": "user", "timestamp": iso(at), "isMeta": true, "isSidechain": true,
            "origin": {"kind": "coordinator"}, "message": {"role": "user", "content": "SECRET"}})
        .to_string()
    };
    world.write("claude/projects/-w/S1.jsonl", &[mention(RUN_A)]);
    // Starts in Build and ends in Check.
    world.write(
        "claude/projects/-w/S1/subagents/agent-a.jsonl",
        &[
            line(390, "a1", "claude-sonnet-test", 1),
            line(410, "a2", "claude-sonnet-test", 2),
        ],
    );
    // Reused in Check.
    world.write(
        "claude/projects/-w/S1/subagents/agent-b.jsonl",
        &[
            line(380, "b1", "claude-opus-test", 4),
            prompt(420),
            line(430, "b2", "claude-opus-test", 8),
        ],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(
        carried(&usage, Stage::Build, "claude-sonnet-test"),
        (Some(1), None)
    );
    assert_eq!(
        carried(&usage, Stage::Check, "claude-sonnet-test"),
        (Some(2), Some(2))
    );
    assert_eq!(
        carried(&usage, Stage::Check, "claude-opus-test"),
        (Some(8), None)
    );
    assert_eq!(usage.fresh(), Some(4 + 15), "totals are unchanged");
}

#[test]
fn codex_subagent_work_is_carried_over_within_its_turn_only() {
    let world = World::new();
    let target = full_run(RUN_A);
    let in_turn = |turn: &str, line: String| line.replace("turn-1", turn);
    world.write(
        "codex/sessions/2026/11/05/rollout-2026-11-05T10-00-00-abc.jsonl",
        &[codex_meta_line("root-1", None), codex_command(RUN_A)],
    );
    // A forked rollout opens with a copy of its parent's history, which has no token records.
    world.write(
        "codex/sessions/2026/11/05/rollout-2026-11-05T10-00-30-def.jsonl",
        &[
            codex_meta_line("sub-1", Some("root-1")),
            json!({"type": "event_msg", "timestamp": iso(10), "payload": {"type": "task_started", "turn_id": "turn-2"}})
                .to_string(),
            in_turn("turn-2", codex_context("gpt-sub")),
            codex_usage(390, "resp-1", 1, 0, 0, 1, 0),
            codex_usage(410, "resp-2", 1, 0, 0, 2, 0),
            in_turn("turn-2", codex_context("gpt-sub")),
            in_turn("turn-2", codex_usage(420, "resp-3", 1, 0, 0, 4, 0)),
        ],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(carried(&usage, Stage::Build, "gpt-sub"), (Some(1), None));
    assert_eq!(carried(&usage, Stage::Check, "gpt-sub"), (Some(6), Some(2)));
}

#[test]
fn copilot_subagent_work_is_carried_over_until_its_next_user_message() {
    let world = World::new();
    let target = full_run(RUN_A);
    let of_agent = |line: String| {
        let mut value: serde_json::Value = serde_json::from_str(&line).unwrap();
        value["agentId"] = json!("agent-1");
        value.to_string()
    };
    let message = |at: u64| {
        of_agent(
            json!({"type": "user.message", "timestamp": iso(at), "data": {"content": "SECRET"}})
                .to_string(),
        )
    };
    let record = |at: u64, call: &str, output: u64| {
        of_agent(copilot_usage(at, call, "gpt-sub", 1, 0, 0, output, true))
    };
    world.write(
        "copilot/session-state/cop-session-1/events.jsonl",
        &[
            copilot_mention(RUN_A),
            message(380),
            record(390, "c1", 1),
            record(410, "c2", 2),
            message(415),
            record(420, "c3", 4),
        ],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(carried(&usage, Stage::Build, "gpt-sub"), (Some(1), None));
    assert_eq!(carried(&usage, Stage::Check, "gpt-sub"), (Some(6), Some(2)));
}

// --- attribution ------------------------------------------------------------------------------------

#[test]
fn usage_is_split_by_stage_ticket_rework_and_work_without_a_ticket() {
    let world = World::new();
    let target = run(
        RUN_A,
        &[
            (0, "define", None, None),
            (100, "build", None, Some("t1")),
            (200, "build", None, Some("t2")),
            (300, "build", None, None),
            (400, "check", None, None),
            (450, "build", Some(1), None),
            (480, "build", Some(1), Some("t2")),
            (490, "check", Some(1), None),
        ],
        None,
        &[],
    );
    let model = "claude-opus-test";
    let lines: Vec<String> = [
        (10, "d"),
        (110, "t1"),
        (210, "t2"),
        (310, "wrap"),
        (410, "chk"),
        (460, "rw"),
        (485, "rw2"),
        (495, "chk2"),
    ]
    .iter()
    .map(|(at, id)| claude_line("S1", *at, id, id, model, (1, 0, 0, 1), 0, false))
    .collect();
    world.write(
        "claude/projects/-w/S1.jsonl",
        &[vec![mention(RUN_A)], lines].concat(),
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(usage.status, UsageStatus::Tracked);
    let key = |row: &UsageRow| (row.stage, row.ticket.clone(), row.rework);
    let got: Vec<_> = usage.rows.iter().map(key).collect();
    assert_eq!(
        got,
        [
            (Stage::Define, None, false),
            (Stage::Build, Some("t1".to_string()), false),
            (Stage::Build, Some("t2".to_string()), false),
            (Stage::Build, None, true),
            (Stage::Build, None, false),
            (Stage::Check, None, false),
        ],
        "tickets in the run's order, then the rework, then work with no ticket"
    );
    // Both rework entries (even with a ticket in progress) are in the rework bucket; both Check entries are Check.
    let rework = usage.rows.iter().find(|r| r.rework).unwrap();
    assert_eq!(rework.tokens.output, Some(2));
    assert_eq!(
        usage
            .rows
            .iter()
            .find(|r| r.stage == Stage::Check)
            .unwrap()
            .tokens
            .output,
        Some(2)
    );
    assert!(usage.no_data.is_empty());
}

#[test]
fn concurrent_runs_in_separate_sessions_never_mix() {
    let world = World::new();
    let a = full_run(RUN_A);
    let b = full_run(RUN_B);
    world.write(
        "claude/projects/-same-folder/SA.jsonl",
        &[
            mention(RUN_A),
            claude_line("SA", 10, "a1", "a1", "m-1", (100, 0, 0, 10), 0, false),
        ],
    );
    world.write(
        "claude/projects/-same-folder/SB.jsonl",
        &[
            mention(RUN_B),
            claude_line("SB", 10, "b1", "b1", "m-1", (7, 0, 0, 3), 0, false),
        ],
    );
    let runs = [a.clone(), b.clone()];
    let for_a = world.collect(&a, &runs);
    let for_b = world.collect(&b, &runs);
    assert_eq!(for_a.rows[0].tokens.input, Some(100));
    assert_eq!(for_b.rows[0].tokens.input, Some(7));
    assert_eq!(for_a.sessions, ["SA"]);
    assert_eq!(for_b.sessions, ["SB"]);
}

#[test]
fn resumed_sessions_are_all_counted_and_a_repeated_response_only_once() {
    let world = World::new();
    let target = run(RUN_A, &[(0, "define", None, None)], None, &["S-first"]);
    // The first session was recorded for the run (it never names the id). The resumed session repeats an old
    // response and adds new ones.
    world.write(
        "claude/projects/-w/S-first.jsonl",
        &[claude_line(
            "S-first",
            10,
            "m1",
            "r1",
            "m-1",
            (5, 0, 0, 1),
            0,
            false,
        )],
    );
    world.write(
        "claude/projects/-w/S-second.jsonl",
        &[
            mention(RUN_A),
            claude_line("S-second", 10, "m1", "r1", "m-1", (5, 0, 0, 1), 0, false),
            claude_line("S-second", 20, "m2", "r2", "m-1", (7, 0, 0, 2), 0, false),
        ],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(usage.rows[0].tokens.input, Some(12));
    assert_eq!(usage.rows[0].tokens.output, Some(3));
    assert_eq!(usage.sessions.len(), 2);
}

// --- coverage ---------------------------------------------------------------------------------------

#[test]
fn missing_unreadable_or_unrecognised_logs_are_not_tracked_with_a_reason_never_zero() {
    let world = World::new();
    let target = full_run(RUN_A);
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(usage.status, UsageStatus::NotTracked);
    assert!(
        usage
            .reason
            .as_deref()
            .unwrap()
            .contains("no Claude Code, Codex or Copilot session logs")
    );
    assert!(usage.rows.is_empty());

    // Logs exist but none names the run.
    world.write(
        "claude/projects/-w/S9.jsonl",
        &[claude_line(
            "S9",
            10,
            "m",
            "r",
            "m-1",
            (1, 0, 0, 1),
            0,
            false,
        )],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(usage.status, UsageStatus::NotTracked);
    assert!(
        usage
            .reason
            .as_deref()
            .unwrap()
            .contains("no session log names this run")
    );

    // A session that names the run but is in a format nobody reads.
    world.write(
        "claude/projects/-w/S2.jsonl",
        &[
            mention(RUN_A),
            json!({"type": "assistant", "usage": {"tokens": "many"}}).to_string(),
        ],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(usage.status, UsageStatus::NotTracked);
    assert!(
        usage
            .notes
            .iter()
            .any(|n| n.contains("no usage entries in a recognised format")),
        "{usage:?}"
    );
}

#[test]
fn a_collection_that_runs_out_of_time_gives_that_as_its_reason() {
    let world = World::new();
    world.write("claude/projects/-w/S1.jsonl", &[mention(RUN_A)]);
    let target = full_run(RUN_A);
    let usage = collect(
        &target,
        std::slice::from_ref(&target),
        &world.roots(),
        T0 + 10_000_000,
        Instant::now()
            .checked_sub(Duration::from_millis(1))
            .unwrap(),
    );
    assert_eq!(
        usage.reason.as_deref(),
        Some("reading the session logs took too long")
    );
}

#[test]
fn recorded_sessions_in_an_unscanned_folder_get_their_own_reason() {
    let world = World::new();
    let target = run(
        RUN_A,
        &[(0, "build", None, None)],
        Some(100),
        &["elsewhere"],
    );
    // No log folder at all.
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(usage.status, UsageStatus::NotTracked);
    let reason = usage.reason.unwrap();
    assert!(
        reason.starts_with(crate::usage::session_attribution::RECORDED_NOT_FOUND),
        "{reason}"
    );

    // An unrelated log exists.
    world.write(
        "claude/projects/-w/S9.jsonl",
        &[claude_line(
            "S9",
            10,
            "m",
            "r",
            "m-1",
            (1, 0, 0, 1),
            0,
            false,
        )],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(usage.status, UsageStatus::NotTracked);
    let reason = usage.reason.unwrap();
    assert!(
        reason.starts_with(crate::usage::session_attribution::RECORDED_NOT_FOUND),
        "{reason}"
    );
    assert!(reason.contains("elsewhere"), "{reason}");
    assert!(reason.contains("CLAUDE_CONFIG_DIR"), "{reason}");
}

#[test]
fn a_run_is_read_from_the_agent_home_it_recorded_instead_of_the_dashboards() {
    let world = World::new();
    let cases = [
        (
            "claude",
            "projects/-w/S1.jsonl",
            vec![
                mention(RUN_A),
                claude_line("S1", 10, "m", "r", "m-1", (3, 0, 0, 1), 0, false),
            ],
        ),
        (
            "codex",
            "sessions/2026/11/05/rollout-2026-11-05T10-00-00-abc.jsonl",
            vec![
                codex_meta_line("root-1", None),
                codex_context("gpt-test"),
                codex_command(RUN_A),
                codex_usage(10, "resp-1", 100, 0, 0, 5, 0),
            ],
        ),
        (
            "copilot",
            "session-state/cop-1/events.jsonl",
            vec![
                copilot_mention(RUN_A),
                copilot_usage(10, "call-1", "gpt-copilot", 100, 0, 0, 5, false),
            ],
        ),
    ];
    for (agent, log, lines) in cases {
        // The agent ran with another home than the dashboard's, such as CLAUDE_CONFIG_DIR=~/.claude-work.
        let home = world.dir.path().join(format!("profile-{agent}"));
        world.write(&format!("profile-{agent}/{log}"), &lines);
        let mut target = run(RUN_A, &[(0, "build", None, None)], Some(100), &[]);
        let unrecorded = world.collect(&target, std::slice::from_ref(&target));
        assert_eq!(unrecorded.status, UsageStatus::NotTracked, "{agent}");

        target
            .agent_homes
            .insert(agent.into(), home.to_str().unwrap().into());
        let usage = world.collect(&target, std::slice::from_ref(&target));
        assert_ne!(usage.status, UsageStatus::NotTracked, "{agent}: {usage:?}");
        assert_eq!(usage.sessions.len(), 1, "{agent}");
        fs::remove_dir_all(&home).unwrap();
    }
}

#[test]
fn recorded_sessions_missing_from_the_recorded_home_name_that_home() {
    let world = World::new();
    let home = world.dir.path().join("claude-work");
    let mut target = run(
        RUN_A,
        &[(0, "build", None, None)],
        Some(100),
        &["elsewhere"],
    );
    target
        .agent_homes
        .insert("claude".into(), home.to_str().unwrap().into());
    let reason = world
        .collect(&target, std::slice::from_ref(&target))
        .reason
        .unwrap();
    assert!(
        reason.contains(&format!("scanned folders: {},", home.display())),
        "{reason}"
    );
}

#[test]
fn a_run_from_before_usage_tracking_is_not_tracked_and_a_late_timeline_is_partial() {
    let world = World::new();
    world.write(
        "claude/projects/-w/S1.jsonl",
        &[
            mention(RUN_A),
            claude_line("S1", 10, "m", "r", "m-1", (3, 0, 0, 1), 0, false),
        ],
    );
    let legacy: Run = serde_json::from_value(json!({"id": RUN_A, "title": "old", "gates": [], "project": "/p", "stage": "build", "status": "running"})).unwrap();
    let usage = world.collect(&legacy, std::slice::from_ref(&legacy));
    assert_eq!(usage.status, UsageStatus::NotTracked);
    assert!(
        usage
            .reason
            .as_deref()
            .unwrap()
            .contains("started before usage tracking")
    );

    // The timeline starts an hour after the run was created (its id is its creation time).
    let late = run(RUN_A, &[(3600, "define", None, None)], None, &[]);
    world.write(
        "claude/projects/-w/S2.jsonl",
        &[
            mention(RUN_A),
            claude_line("S2", 3700, "m2", "r2", "m-1", (3, 0, 0, 1), 0, false),
        ],
    );
    let usage = world.collect(&late, std::slice::from_ref(&late));
    assert_eq!(usage.status, UsageStatus::Partial);
    assert!(
        usage.notes.iter().any(|n| n.contains("usage before")),
        "{usage:?}"
    );
}

// --- privacy ----------------------------------------------------------------------------------------

// --- pauses and idle gaps ---------------------------------------------------------------------------

fn usage_limit_line(at: u64) -> String {
    json!({"type": "assistant", "isApiErrorMessage": true, "error": "rate_limit", "timestamp": iso(at),
        "message": {"model": "<synthetic>", "content": [{"type": "text", "text": "SECRET limit text"}],
            "usage": {"input_tokens": 0, "output_tokens": 0}}})
    .to_string()
}

fn activity_line(kind: &str, at: u64) -> String {
    json!({"type": kind, "timestamp": iso(at), "message": {"content": "SECRET text"}}).to_string()
}

/// The end of a Codex turn that failed with the given error.
fn codex_limit_line(ts: &str, error: &str) -> String {
    json!({"type":"event_msg", "timestamp":ts, "payload":{"type":"task_complete", "turn_id":"t",
        "last_agent_message":null, "error":{"message":"SECRET", "codex_error_info":error}}})
    .to_string()
}

/// A Copilot `session.error` of the given type.
fn copilot_error_line(ts: &str, error_type: &str) -> String {
    json!({"type":"session.error", "timestamp":ts,
        "data":{"errorType":error_type, "errorCode":"SECRET", "message":"SECRET", "statusCode":402}})
    .to_string()
}

/// A run from second 0 whose Claude session `S1` names it, with the given extra log lines.
fn pause_world(lines: Vec<String>) -> (World, Run) {
    let world = World::new();
    let target = run(RUN_A, &[(0, "build", None, None)], None, &[]);
    let mut all = vec![mention(RUN_A)];
    all.extend(lines);
    world.write("claude/projects/-w/S1.jsonl", &all);
    (world, target)
}

fn at(seconds: u64) -> u64 {
    T0 + seconds * 1000
}

#[test]
fn a_usage_limit_with_no_later_activity_is_an_unresumed_pause_and_is_not_a_model_row() {
    let (world, target) = pause_world(vec![activity_line("assistant", 10), usage_limit_line(20)]);
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(
        usage.pauses,
        vec![Pause {
            kind: PauseKind::UsageLimit,
            at: at(20),
            resumed_at: None
        }]
    );
    assert!(usage.idle.is_empty());
    // The synthetic limit message is neither a row nor a note about a skipped line.
    assert!(usage.rows.is_empty());
    assert!(
        !usage
            .notes
            .iter()
            .any(|note| note.contains("no usable model"))
    );
}

#[test]
fn a_recorded_codex_log_that_is_too_large_gets_a_note() {
    let world = World::new();
    let path = world
        .dir
        .path()
        .join("codex/sessions/2026/11/05/rollout-2026-11-05T10-00-00-cdx1.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    // A sparse file: larger than the reader's limit without writing it.
    fs::File::create(path)
        .unwrap()
        .set_len(65 * 1024 * 1024)
        .unwrap();
    let target = run(RUN_A, &[(0, "build", None, None)], None, &["cdx1"]);
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert!(
        usage
            .notes
            .iter()
            .any(|note| note.contains("larger than 64 MiB")),
        "{:?}",
        usage.notes
    );
}

#[test]
fn a_virtual_tool_call_line_is_skipped_without_a_note_and_real_responses_still_count() {
    let virtual_line = json!({"type": "assistant", "isVirtual": true, "isApiErrorMessage": false, "timestamp": iso(15),
        "message": {"model": "<synthetic>", "content": [{"type": "tool_use", "name": "Bash"}],
            "usage": {"input_tokens": 0, "output_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0}}})
    .to_string();
    let real = claude_line(
        "S1",
        10,
        "m1",
        "r1",
        "claude-opus-test",
        (4, 0, 0, 6),
        0,
        false,
    );
    let (world, target) = pause_world(vec![real, virtual_line]);
    let usage = world.collect(&target, std::slice::from_ref(&target));
    let build = rows_of(&usage, Stage::Build);
    assert_eq!(build.len(), 1);
    assert_eq!(build[0].tokens.input, Some(4));
    assert_eq!(build[0].tokens.output, Some(6));
    assert!(usage.notes.is_empty(), "{:?}", usage.notes);
}

#[test]
fn copilot_coordinator_response_needs_attention_until_the_user_replies() {
    let world = World::new();
    let target = run(RUN_A, &[(0, "build", None, None)], None, &["c1"]);
    let response = vec![
        json!({"type":"assistant.message", "timestamp":iso(10), "data":{"content":"Can we skip this?", "toolRequests":[]}}).to_string(),
        json!({"type":"assistant.turn_end", "timestamp":iso(11), "data":{}}).to_string(),
    ];
    world.write("copilot/session-state/c1/events.jsonl", &response);
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(
        usage.attention.as_ref().map(|p| p.kind),
        Some(PauseKind::AgentStopped)
    );
    let mut answered = response;
    answered.push(
        json!({"type":"user.message", "timestamp":iso(20), "data":{"content":"Continue"}})
            .to_string(),
    );
    world.write("copilot/session-state/c1/events.jsonl", &answered);
    assert!(
        world
            .collect(&target, std::slice::from_ref(&target))
            .attention
            .is_none()
    );
}

#[test]
fn copilot_compaction_is_a_pause_that_ends_at_the_next_message_of_the_session() {
    let world = World::new();
    let target = run(RUN_A, &[(0, "build", None, None)], None, &["c1"]);
    let start = json!({"type":"session.compaction_start", "timestamp":iso(10),
        "data":{"trigger":"threshold", "execution":"background"}})
    .to_string();
    let subagent = json!({"type":"assistant.message", "agentId":"sub", "timestamp":iso(15),
        "data":{"content":"SECRET", "toolRequests":[]}})
    .to_string();
    let mut lines = vec![start, subagent];
    world.write("copilot/session-state/c1/events.jsonl", &lines);
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(
        usage.pauses,
        vec![Pause {
            kind: PauseKind::Compaction,
            at: at(10),
            resumed_at: None
        }]
    );
    lines.push(
        json!({"type":"assistant.message", "timestamp":iso(20), "data":{"content":"SECRET", "toolRequests":[]}})
            .to_string(),
    );
    world.write("copilot/session-state/c1/events.jsonl", &lines);
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(usage.pauses[0].resumed_at, Some(at(20)));
}

#[test]
fn copilot_quota_and_rate_limit_errors_are_usage_limit_pauses() {
    let world = World::new();
    let target = run(RUN_A, &[(0, "build", None, None)], None, &["c1"]);
    let message = |seconds: u64| {
        json!({"type":"user.message", "timestamp":iso(seconds), "data":{"content":"Continue"}})
            .to_string()
    };
    let mut subagent: serde_json::Value =
        serde_json::from_str(&copilot_error_line(&iso(6), "quota")).unwrap();
    subagent["agentId"] = json!("sub");
    let mut lines = vec![
        copilot_error_line(&iso(5), "authentication"),
        subagent.to_string(),
        copilot_error_line(&iso(10), "quota"),
        message(15),
        copilot_error_line(&iso(20), "rate_limit"),
    ];
    let pauses = |lines: &[String]| {
        world.write("copilot/session-state/c1/events.jsonl", lines);
        world
            .collect(&target, std::slice::from_ref(&target))
            .pauses
            .iter()
            .map(|p| (p.kind, p.at, p.resumed_at))
            .collect::<Vec<_>>()
    };
    let first = (PauseKind::UsageLimit, at(10), Some(at(15)));
    assert_eq!(
        pauses(&lines),
        [first, (PauseKind::UsageLimit, at(20), None)]
    );
    lines.push(message(50));
    assert_eq!(
        pauses(&lines),
        [first, (PauseKind::UsageLimit, at(20), Some(at(50)))]
    );
}

#[test]
fn an_unanswered_request_in_an_overtaken_session_does_not_need_attention() {
    let world = World::new();
    let target = run(RUN_A, &[(0, "build", None, None)], None, &["c1", "c2"]);
    let ask = [
        json!({"type":"tool.execution_start", "timestamp":iso(10), "data":{"toolName":"ask_user", "toolCallId":"t1"}}).to_string(),
    ];
    world.write("copilot/session-state/c1/events.jsonl", &ask);
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert!(usage.attention_requested);
    let resumed = [
        json!({"type":"user.message", "timestamp":iso(20), "data":{"content":"Continue"}})
            .to_string(),
    ];
    world.write("copilot/session-state/c2/events.jsonl", &resumed);
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert!(usage.attention.is_none());
}

#[test]
fn codex_coordinator_response_needs_attention_until_the_next_turn() {
    let world = World::new();
    let target = run(RUN_A, &[(0, "build", None, None)], None, &["s1"]);
    let mut lines = vec![
        codex_meta_line("s1", None),
        json!({"type":"event_msg", "timestamp":iso(10), "payload":{"type":"task_complete"}})
            .to_string(),
    ];
    let path = "codex/sessions/2026/11/05/rollout-fixture.jsonl";
    world.write(path, &lines);
    assert_eq!(
        world
            .collect(&target, std::slice::from_ref(&target))
            .attention
            .as_ref()
            .map(|p| p.kind),
        Some(PauseKind::AgentStopped)
    );
    lines.push(
        json!({"type":"event_msg", "timestamp":iso(20), "payload":{"type":"task_started"}})
            .to_string(),
    );
    world.write(path, &lines);
    assert!(
        world
            .collect(&target, std::slice::from_ref(&target))
            .attention
            .is_none()
    );
}

#[test]
fn codex_compaction_and_a_usage_limit_error_are_pauses_that_end_at_the_next_message() {
    let world = World::new();
    let target = run(RUN_A, &[(0, "build", None, None)], None, &["s1"]);
    let token_count = |at: u64, used: f64| {
        json!({"type":"event_msg", "timestamp":iso(at), "payload":{"type":"token_count", "info":null,
            "rate_limits":{"primary":{"used_percent":used, "window_minutes":300}, "secondary":null}}})
        .to_string()
    };
    let message = |at: u64, role: &str| {
        json!({"type":"response_item", "timestamp":iso(at),
            "payload":{"type":"message", "role":role, "content":[{"type":"output_text", "text":"SECRET"}]}})
        .to_string()
    };
    let mut lines = vec![
        codex_meta_line("s1", None),
        token_count(5, 99.0),
        json!({"type":"compacted", "timestamp":iso(10), "payload":{"message":"SECRET"}})
            .to_string(),
        message(20, "assistant"),
        json!({"type":"event_msg", "timestamp":iso(25), "payload":{"type":"context_compacted"}})
            .to_string(),
        token_count(29, 100.0),
        codex_limit_line(&iso(30), "usage_limit_exceeded"),
    ];
    let path = "codex/sessions/2026/11/05/rollout-fixture.jsonl";
    let sub = "codex/sessions/2026/11/05/rollout-sub.jsonl";
    world.write(
        sub,
        &[
            codex_meta_line("sub-1", Some("s1")),
            json!({"type":"compacted", "timestamp":iso(40), "payload":{"message":""}}).to_string(),
        ],
    );
    world.write(path, &lines);
    let usage = world.collect(&target, std::slice::from_ref(&target));
    let kinds: Vec<_> = usage.pauses.iter().map(|p| (p.kind, p.at)).collect();
    assert_eq!(
        kinds,
        vec![
            (PauseKind::Compaction, at(10)),
            (PauseKind::Compaction, at(25)),
            (PauseKind::UsageLimit, at(30)),
        ]
    );
    assert_eq!(usage.pauses[0].resumed_at, Some(at(20)));
    assert_eq!(usage.pauses[2].resumed_at, None);
    lines.push(message(50, "user"));
    world.write(path, &lines);
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(usage.pauses[2].resumed_at, Some(at(50)));
}

#[test]
fn codex_pause_ends_at_a_user_or_agent_message_event() {
    let world = World::new();
    let target = run(RUN_A, &[(0, "build", None, None)], None, &["s1"]);
    let compacted = |at: u64| {
        json!({"type":"compacted", "timestamp":iso(at), "payload":{"message":""}}).to_string()
    };
    let event = |at: u64, kind: &str| {
        json!({"type":"event_msg", "timestamp":iso(at), "payload":{"type":kind, "message":"SECRET"}})
            .to_string()
    };
    world.write(
        "codex/sessions/2026/11/05/rollout-fixture.jsonl",
        &[
            codex_meta_line("s1", None),
            compacted(10),
            event(20, "agent_message"),
            compacted(30),
            event(40, "user_message"),
        ],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    let resumed: Vec<_> = usage.pauses.iter().map(|p| p.resumed_at).collect();
    assert_eq!(resumed, vec![Some(at(20)), Some(at(40))]);
}

#[test]
fn codex_async_request_survives_progress_and_waits_for_user_message() {
    let world = World::new();
    let mut target = run(RUN_A, &[(0, "build", None, None)], None, &["s1"]);
    target.agent_updated_at = Some(at(20));
    let path = "codex/sessions/2026/11/05/rollout-fixture.jsonl";
    let mut lines = vec![
        codex_meta_line("s1", None),
        json!({"type":"response_item", "timestamp":iso(10), "payload":{"type":"function_call", "name":"request_user_input_async", "call_id":"a"}}).to_string(),
        json!({"type":"response_item", "timestamp":iso(11), "payload":{"type":"function_call_output", "call_id":"a"}}).to_string(),
    ];
    world.write(path, &lines);
    assert!(
        world
            .collect(&target, std::slice::from_ref(&target))
            .attention
            .is_some()
    );
    lines.push(json!({"type":"response_item", "timestamp":iso(30), "payload":{"type":"message", "role":"user"}}).to_string());
    world.write(path, &lines);
    assert!(
        world
            .collect(&target, std::slice::from_ref(&target))
            .attention
            .is_none()
    );
}

// --- blocking and resuming through the store --------------------------------------------------------

mod auto_block {
    use super::*;
    use crate::run::{RunEventKind, RunStatus, RunStore, UpdateRun};

    struct Fixture {
        world: World,
        store: RunStore,
        settings: UsageSettings,
        id: String,
        /// When the run's timeline began, in milliseconds.
        began: u64,
        lines: Vec<String>,
    }

    impl Fixture {
        fn new() -> Self {
            let world = World::new();
            // A run that began six hours ago, so the log moments after it are in the past.
            let began = crate::run::updated_now().unwrap() - 6 * 3_600_000;
            let id = format!("{}", u128::from(began) * 1_000_000);
            let path = world.dir.path().join("runs.json");
            fs::write(
                &path,
                json!([{"id": id, "title": "task", "gates": [], "project": "/work", "stage": "build", "status": "running",
                    "updated_at": began, "timeline": [{"at": began, "stage": "build"}]}])
                .to_string(),
            )
            .unwrap();
            let store = RunStore::open(&path).unwrap();
            let settings = UsageSettings {
                enabled: true,
                roots: world.roots(),
                budget: Duration::from_secs(10),
                settle: Vec::new(),
            };
            Self {
                world,
                store,
                settings,
                lines: vec![mention(&id)],
                id,
                began,
            }
        }

        /// Appends a log line `ms` after the run began and collects.
        fn log(&mut self, make: impl Fn(&str) -> String, ms: u64) -> Run {
            let ts = timestamps::iso(self.began + ms);
            self.lines.push(make(&ts));
            self.world.write("claude/projects/-w/S1.jsonl", &self.lines);
            collect_and_store(&self.store, &self.id, &self.settings).unwrap();
            self.run()
        }

        fn limit(&mut self, ms: u64) -> Run {
            self.log(
                |ts| json!({"type": "assistant", "isApiErrorMessage": true, "error": "rate_limit", "timestamp": ts,
                    "message": {"model": "<synthetic>", "usage": {"input_tokens": 0, "output_tokens": 0}}}).to_string(),
                ms,
            )
        }

        fn activity(&mut self, ms: u64) -> Run {
            self.log(
                |ts| {
                    json!({"type": "assistant", "timestamp": ts, "message": {"content": "x"}})
                        .to_string()
                },
                ms,
            )
        }

        fn run(&self) -> Run {
            self.store.get(&self.id).unwrap().unwrap()
        }

        fn agent_update(&self, status: RunStatus, reason: Option<&str>) {
            match status {
                RunStatus::Blocked => {
                    let request = crate::run::LifecycleRequest::Block {
                        reason: reason.unwrap().into(),
                    };
                    self.store.transition(&self.id, request).unwrap();
                }
                RunStatus::Running => {
                    self.store.update(&self.id, UpdateRun::default()).unwrap();
                }
                RunStatus::Done => panic!("This helper does not complete runs"),
            }
        }
    }

    #[test]
    fn a_finished_response_alerts_and_the_next_user_message_resumes() {
        let mut f = Fixture::new();
        let blocked = f.log(
            |ts| {
                json!({"type":"assistant", "timestamp":ts,
            "message":{"stop_reason":"end_turn", "content":[{"type":"text", "text":"What next?"}]}})
                .to_string()
            },
            1_000,
        );
        assert_eq!(blocked.status, RunStatus::Blocked);
        assert_eq!(
            blocked.blocking_reason.as_deref(),
            Some("Agent stopped; it may need you")
        );
        let resumed = f.log(
            |ts| {
                json!({"type":"user", "timestamp":ts,
            "message":{"content":"Continue"}})
                .to_string()
            },
            2_000,
        );
        assert_eq!(resumed.status, RunStatus::Running);
    }

    #[test]
    fn explicit_request_survives_later_progress_until_session_response() {
        let mut f = Fixture::new();
        f.lines.push(
            json!({"type":"assistant", "timestamp":timestamps::iso(f.began + 1_000),
            "message":{"content":[{"type":"tool_use","name":"AskUserQuestion","id":"a"}]}})
            .to_string(),
        );
        f.world.write("claude/projects/-w/S1.jsonl", &f.lines);
        f.agent_update(RunStatus::Running, None);
        collect_and_store(&f.store, &f.id, &f.settings).unwrap();
        assert_eq!(f.run().status, RunStatus::Blocked);
        assert!(f.run().needs_you(), "an explicit request needs attention");
        collect_and_store(&f.store, &f.id, &f.settings).unwrap();
        assert_eq!(f.run().status, RunStatus::Blocked);
        let resumed = f.log(
            |ts| {
                json!({"type":"user", "timestamp":ts,
            "message":{"content":[{"type":"tool_result","tool_use_id":"a"}]}})
                .to_string()
            },
            2_000,
        );
        assert_eq!(resumed.status, RunStatus::Running);
        assert!(
            !resumed.needs_you(),
            "the answer clears the attention indication"
        );
    }

    #[test]
    fn an_explicit_resume_holds_until_a_newer_question() {
        let mut f = Fixture::new();
        let question = |ts: &str| {
            json!({"type":"assistant", "timestamp":ts,
                "message":{"content":[{"type":"tool_use","name":"AskUserQuestion","id":ts}]}})
            .to_string()
        };
        assert_eq!(f.log(question, 1_000).status, RunStatus::Blocked);
        let resume = crate::run::LifecycleRequest::Resume {
            source: "agent".into(),
        };
        f.store.transition(&f.id, resume).unwrap();
        let resumed_at = f.run().events.last().expect("a resume event").at;

        collect_and_store(&f.store, &f.id, &f.settings).unwrap();
        assert_eq!(f.run().status, RunStatus::Running);

        // Collection ignores log moments in the future, so let the clock pass the newer question's.
        let asked_at = resumed_at + 1;
        while crate::run::updated_now().unwrap() < asked_at {
            std::thread::yield_now();
        }
        let blocked_again = f.log(question, asked_at - f.began);
        assert_eq!(blocked_again.status, RunStatus::Blocked);
    }

    #[test]
    fn finished_response_before_progress_does_not_alert() {
        let mut f = Fixture::new();
        f.lines.push(
            json!({"type":"assistant", "timestamp":timestamps::iso(f.began + 1_000),
            "message":{"stop_reason":"end_turn"}})
            .to_string(),
        );
        f.world.write("claude/projects/-w/S1.jsonl", &f.lines);
        f.agent_update(RunStatus::Running, None);
        collect_and_store(&f.store, &f.id, &f.settings).unwrap();
        assert_eq!(f.run().status, RunStatus::Running);
    }

    #[test]
    fn user_attention_is_checked_when_token_usage_is_disabled() {
        let mut f = Fixture::new();
        f.settings.enabled = false;
        let blocked = f.log(
            |ts| {
                json!({"type":"assistant", "timestamp":ts,
            "message":{"stop_reason":"end_turn", "content":[{"type":"text", "text":"What next?"}]}})
                .to_string()
            },
            1_000,
        );
        assert_eq!(blocked.status, RunStatus::Blocked);
        assert_eq!(
            blocked.blocking_reason.as_deref(),
            Some("Agent stopped; it may need you")
        );
        assert_eq!(blocked.usage.unwrap().status, UsageStatus::NotTracked);
    }

    #[test]
    fn another_coordinator_session_does_not_answer_an_outstanding_request() {
        let mut f = Fixture::new();
        let blocked = f.log(
            |ts| {
                json!({"type":"assistant", "timestamp":ts,
            "message":{"stop_reason":"end_turn", "content":[{"type":"text", "text":"What next?"}]}})
                .to_string()
            },
            1_000,
        );
        assert_eq!(blocked.status, RunStatus::Blocked);
        f.world.write(
            "claude/projects/-w/S2.jsonl",
            &[
                mention(&f.id),
                json!({"type":"user", "timestamp": timestamps::iso(f.began + 2_000),
                "message":{"content":"Other session"}})
                .to_string(),
            ],
        );
        collect_and_store(&f.store, &f.id, &f.settings).unwrap();
        assert_eq!(
            f.run().blocking_reason.as_deref(),
            Some("Agent stopped; it may need you")
        );
    }

    #[test]
    fn a_manual_block_with_compaction_wording_stays_visible_after_log_activity() {
        let mut f = Fixture::new();
        let reason = "Context compaction in progress";
        f.agent_update(RunStatus::Blocked, Some(reason));
        let after_response = f.log(
            |ts| {
                json!({"type":"assistant", "timestamp":ts, "message":{"stop_reason":"end_turn"}})
                    .to_string()
            },
            1_000,
        );
        assert_eq!(after_response.blocking_reason.as_deref(), Some(reason));
        assert!(
            after_response.needs_you(),
            "a manual block should still need attention after an agent response (source {:?}, reason {:?})",
            after_response.block_source,
            after_response.blocking_reason
        );
        let after_answer = f.log(
            |ts| {
                json!({"type":"user", "timestamp":ts, "message":{"content":"Continue"}}).to_string()
            },
            2_000,
        );
        assert_eq!(after_answer.status, RunStatus::Blocked);
        assert_eq!(after_answer.blocking_reason.as_deref(), Some(reason));
        assert!(
            after_answer.needs_you(),
            "a manual block should still need attention after a user reply (source {:?}, reason {:?})",
            after_answer.block_source,
            after_answer.blocking_reason
        );
        assert_eq!(after_answer.events, after_response.events);
    }

    #[test]
    fn compaction_blocks_and_resumes_without_requesting_attention() {
        let mut f = Fixture::new();
        let blocked = f.log(
            |ts| json!({"type":"system", "subtype":"compact_boundary", "timestamp":ts}).to_string(),
            1_000,
        );
        assert_eq!(blocked.status, RunStatus::Blocked);
        assert_eq!(
            blocked.blocking_reason.as_deref(),
            Some("Context compaction in progress")
        );
        assert!(
            !blocked.needs_you(),
            "an automatic compaction block should clear on its own (source {:?}, reason {:?})",
            blocked.block_source,
            blocked.blocking_reason
        );
        assert_eq!(blocked.events[0].kind, RunEventKind::Blocked);
        let resumed = f.activity(2_000);
        assert_eq!(resumed.status, RunStatus::Running);
        assert_eq!(resumed.events[1].kind, RunEventKind::Resumed);
    }

    #[test]
    fn a_usage_limit_blocks_the_run_and_later_activity_resumes_it() {
        let mut f = Fixture::new();
        let blocked = f.limit(1_000);
        assert_eq!(blocked.status, RunStatus::Blocked);
        assert!(blocked.needs_you(), "a usage limit may need attention");
        assert_eq!(
            blocked.blocking_reason.as_deref(),
            Some("Usage limit reached")
        );
        let event = blocked.events.last().unwrap();
        assert_eq!(event.kind, RunEventKind::Blocked);
        assert_eq!(event.reason.as_deref(), Some("Usage limit reached"));
        assert_eq!(event.at, f.began + 1_000);

        // Collecting again with nothing new adds no event.
        collect_and_store(&f.store, &f.id, &f.settings).unwrap();
        assert_eq!(f.run().events.len(), 1);

        let resumed = f.activity(3_600_000);
        assert_eq!(resumed.status, RunStatus::Running);
        assert_eq!(resumed.blocking_reason, None);
        let event = resumed.events.last().unwrap();
        assert_eq!(event.kind, RunEventKind::Resumed);
        assert_eq!(event.at, f.began + 3_600_000);
        assert_eq!(resumed.events.len(), 2);
        assert_eq!(
            resumed.usage.unwrap().pauses[0].resumed_at,
            Some(f.began + 3_600_000)
        );
    }

    #[derive(Clone, Copy)]
    enum Log {
        Claude,
        Codex,
        Copilot,
    }

    /// One coordinator session of a run shared by two, in the given agent's log format.
    struct Session {
        log: Log,
        path: String,
        lines: Vec<String>,
    }

    impl Session {
        fn new(f: &Fixture, log: Log, name: &str) -> Self {
            let ts = timestamps::iso(f.began);
            let command = format!("jidoka run update {}", f.id);
            let (path, lines) = match log {
                Log::Claude => (
                    format!("claude/projects/-w/{name}.jsonl"),
                    vec![mention(&f.id)],
                ),
                Log::Codex => (
                    // Rollouts are filed by day, and days before the run are not read.
                    format!(
                        "codex/sessions/{}/rollout-{name}.jsonl",
                        timestamps::day(f.began).replace('-', "/")
                    ),
                    vec![
                        codex_meta_line(name, None),
                        json!({"type":"response_item", "timestamp":ts, "payload":{"type":"function_call",
                            "name":"exec_command", "call_id":"c",
                            "arguments":json!({"cmd": command}).to_string()}})
                        .to_string(),
                    ],
                ),
                Log::Copilot => (
                    format!("copilot/session-state/{name}/events.jsonl"),
                    vec![
                        json!({"type":"assistant.message", "timestamp":ts, "data":{"apiCallId":"m",
                            "content":"", "toolRequests":[{"toolCallId":"t", "name":"bash",
                            "arguments":{"command": command}}]}})
                        .to_string(),
                    ],
                ),
            };
            Self { log, path, lines }
        }

        fn append(&mut self, f: &Fixture, new: &[String]) -> Run {
            self.lines.extend_from_slice(new);
            f.world.write(&self.path, &self.lines);
            collect_and_store(&f.store, &f.id, &f.settings).unwrap();
            f.run()
        }

        fn finish(&mut self, f: &Fixture, ms: u64) -> Run {
            let ts = timestamps::iso(f.began + ms);
            let lines = match self.log {
                Log::Claude => vec![json!({"type":"assistant", "timestamp":ts,
                    "message":{"content":"x", "stop_reason":"end_turn"}})],
                Log::Codex => vec![json!({"type":"event_msg", "timestamp":ts,
                    "payload":{"type":"task_complete"}})],
                Log::Copilot => vec![
                    json!({"type":"assistant.message", "timestamp":ts,
                        "data":{"content":"Done", "toolRequests":[]}}),
                    json!({"type":"assistant.turn_end", "timestamp":ts, "data":{}}),
                ],
            };
            let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
            self.append(f, &lines)
        }

        fn limit(&mut self, f: &Fixture, ms: u64) -> Run {
            let ts = timestamps::iso(f.began + ms);
            let line = match self.log {
                Log::Claude => json!({"type":"assistant", "isApiErrorMessage":true,
                    "error":"rate_limit", "timestamp":ts, "message":{"model":"<synthetic>"}})
                .to_string(),
                Log::Codex => codex_limit_line(&ts, "usage_limit_exceeded"),
                Log::Copilot => copilot_error_line(&ts, "quota"),
            };
            self.append(f, &[line])
        }

        fn user_message(&mut self, f: &Fixture, ms: u64) -> Run {
            let ts = timestamps::iso(f.began + ms);
            let line = match self.log {
                Log::Claude => json!({"type":"user", "timestamp":ts,
                    "message":{"content":"Continue"}}),
                Log::Codex => json!({"type":"response_item", "timestamp":ts,
                    "payload":{"type":"message", "role":"user"}}),
                Log::Copilot => json!({"type":"user.message", "timestamp":ts,
                    "data":{"content":"Continue"}}),
            };
            self.append(f, &[line.to_string()])
        }
    }

    fn a_later_limit_wins_over_another_sessions_finish(log: Log) {
        let f = Fixture::new();
        let mut first = Session::new(&f, log, "a");
        let mut second = Session::new(&f, log, "b");
        assert_eq!(
            first.finish(&f, 1_000).blocking_reason.as_deref(),
            Some("Agent stopped; it may need you")
        );

        let limited = second.limit(&f, 2_000);
        assert_eq!(limited.status, RunStatus::Blocked);
        assert_eq!(
            limited.blocking_reason.as_deref(),
            Some("Usage limit reached")
        );

        let resumed = second.user_message(&f, 3_000);
        assert_eq!(resumed.status, RunStatus::Running);
        assert_eq!(resumed.blocking_reason, None);
    }

    fn a_later_finish_wins_over_another_sessions_limit(log: Log) {
        let f = Fixture::new();
        let mut first = Session::new(&f, log, "a");
        let mut second = Session::new(&f, log, "b");
        assert_eq!(
            second.limit(&f, 1_000).blocking_reason.as_deref(),
            Some("Usage limit reached")
        );

        let stopped = first.finish(&f, 2_000);
        assert_eq!(stopped.status, RunStatus::Blocked);
        assert_eq!(
            stopped.blocking_reason.as_deref(),
            Some("Agent stopped; it may need you")
        );
    }

    #[test]
    fn a_later_claude_usage_limit_wins_over_another_sessions_finish() {
        a_later_limit_wins_over_another_sessions_finish(Log::Claude);
    }

    #[test]
    fn a_later_codex_usage_limit_wins_over_another_sessions_finish() {
        a_later_limit_wins_over_another_sessions_finish(Log::Codex);
    }

    #[test]
    fn a_later_copilot_usage_limit_wins_over_another_sessions_finish() {
        a_later_limit_wins_over_another_sessions_finish(Log::Copilot);
    }

    #[test]
    fn a_later_claude_finish_wins_over_another_sessions_usage_limit() {
        a_later_finish_wins_over_another_sessions_limit(Log::Claude);
    }

    #[test]
    fn a_later_codex_finish_wins_over_another_sessions_usage_limit() {
        a_later_finish_wins_over_another_sessions_limit(Log::Codex);
    }

    #[test]
    fn a_later_copilot_finish_wins_over_another_sessions_usage_limit() {
        a_later_finish_wins_over_another_sessions_limit(Log::Copilot);
    }

    #[test]
    fn a_copilot_usage_limit_replaces_the_stopped_reason_until_the_next_message() {
        let f = Fixture::new();
        let ts = |ms: u64| timestamps::iso(f.began + ms);
        let claim = json!({"type":"assistant.message", "timestamp":ts(0), "data":{"apiCallId":"m",
            "content":"", "toolRequests":[{"toolCallId":"t", "name":"bash",
            "arguments":{"command": format!("jidoka run update {}", f.id)}}]}})
        .to_string();
        let mut lines = vec![claim];
        let mut collect = |new: &[String]| {
            lines.extend_from_slice(new);
            f.world
                .write("copilot/session-state/c1/events.jsonl", &lines);
            collect_and_store(&f.store, &f.id, &f.settings).unwrap();
            f.run()
        };
        let answer = |ms: u64| {
            json!({"type":"assistant.message", "timestamp":ts(ms),
                "data":{"content":"Partial answer", "toolRequests":[]}})
            .to_string()
        };
        let turn_end = |ms: u64| {
            json!({"type":"assistant.turn_end", "timestamp":ts(ms), "data":{}}).to_string()
        };

        let limited = collect(&[
            answer(1_000),
            turn_end(2_000),
            copilot_error_line(&ts(3_000), "quota"),
        ]);
        assert_eq!(limited.status, RunStatus::Blocked);
        assert_eq!(
            limited.blocking_reason.as_deref(),
            Some("Usage limit reached")
        );

        let message =
            json!({"type":"user.message", "timestamp":ts(4_000), "data":{"content":"Continue"}})
                .to_string();
        let resumed = collect(&[message]);
        assert_eq!(resumed.status, RunStatus::Running);
        assert_eq!(
            resumed.usage.unwrap().pauses[0].resumed_at,
            Some(f.began + 4_000)
        );
    }

    #[test]
    fn a_codex_usage_limit_names_the_block_reason_and_later_activity_resumes_the_run() {
        let f = Fixture::new();
        let ts = |ms: u64| timestamps::iso(f.began + ms);
        let claim =
            json!({"type":"response_item", "timestamp":ts(0), "payload":{"type":"function_call",
            "name":"exec_command", "call_id":"c",
            "arguments":json!({"cmd": format!("jidoka run update {}", f.id)}).to_string()}})
            .to_string();
        let mut lines = vec![codex_meta_line("s1", None), claim];
        // Rollouts are filed by day, and days before the run are not read.
        let path = format!(
            "codex/sessions/{}/rollout-fixture.jsonl",
            timestamps::day(f.began).replace('-', "/")
        );
        let mut collect = |line: String| {
            lines.push(line);
            f.world.write(&path, &lines);
            collect_and_store(&f.store, &f.id, &f.settings).unwrap();
            f.run()
        };

        let other = collect(codex_limit_line(&ts(1_000), "other"));
        assert_eq!(
            other.blocking_reason.as_deref(),
            Some("Agent stopped; it may need you")
        );
        let started = |ms: u64| {
            json!({"type":"event_msg", "timestamp":ts(ms), "payload":{"type":"task_started"}})
                .to_string()
        };
        assert_eq!(collect(started(2_000)).status, RunStatus::Running);

        let limited = collect(codex_limit_line(&ts(3_000), "usage_limit_exceeded"));
        assert_eq!(limited.status, RunStatus::Blocked);
        assert_eq!(
            limited.blocking_reason.as_deref(),
            Some("Usage limit reached")
        );

        let message = json!({"type":"response_item", "timestamp":ts(4_000),
            "payload":{"type":"message", "role":"user"}})
        .to_string();
        let resumed = collect(message);
        assert_eq!(resumed.status, RunStatus::Running);
        assert_eq!(
            resumed.usage.unwrap().pauses[0].resumed_at,
            Some(f.began + 4_000)
        );
    }

    #[test]
    fn watching_collects_working_and_pause_blocked_runs_but_not_done_or_long_idle_ones() {
        let mut f = Fixture::new();
        f.limit(1_000);
        // A pause seen only by the watcher: wipe the block, keep the log, and let the watcher find it.
        f.lines.push(
            json!({"type": "assistant", "timestamp": timestamps::iso(f.began + 3_600_000), "message": {"content": "x"}})
                .to_string(),
        );
        f.world.write("claude/projects/-w/S1.jsonl", &f.lines);
        let now = crate::run::updated_now().unwrap();
        collect_active(&f.store, &f.settings, now).unwrap();
        assert_eq!(f.run().status, RunStatus::Running, "resumed with no update");

        // Long idle: the watcher leaves a run alone.
        let mut idle = Fixture::new();
        idle.lines.push(
            json!({"type": "assistant", "isApiErrorMessage": true, "error": "rate_limit",
                "timestamp": timestamps::iso(idle.began + 1_000), "message": {"model": "<synthetic>", "usage": {}}}).to_string(),
        );
        idle.world.write("claude/projects/-w/S1.jsonl", &idle.lines);
        let later = crate::run::updated_now().unwrap() + 8 * 24 * 60 * 60 * 1000;
        collect_active(&idle.store, &idle.settings, later).unwrap();
        assert_eq!(idle.run().status, RunStatus::Running);
        let now = crate::run::updated_now().unwrap();
        collect_active(&idle.store, &idle.settings, now).unwrap();
        assert_eq!(idle.run().status, RunStatus::Blocked);

        // Done runs are not collected at all.
        let done = Fixture::new();
        done.store
            .update(
                &done.id,
                crate::run::parse_update(&["--mode", "fast", "--summary", "finish=Completed"])
                    .unwrap(),
            )
            .unwrap();
        crate::test_support::advance_to(&done.store, &done.id, Stage::Finish);
        crate::test_support::force_advance(&done.store, &done.id, None);
        collect_active(&done.store, &done.settings, now).unwrap();
        assert!(done.run().usage.is_none());
    }

    #[test]
    fn startup_collects_a_recent_done_run_whose_recorded_sessions_were_not_found() {
        let f = Fixture::new();
        let session = "0a1b2c3d-session";
        f.store
            .update(
                &f.id,
                crate::run::parse_update(&[
                    "--mode",
                    "fast",
                    "--summary",
                    "finish=Completed",
                    "--session",
                    session,
                ])
                .unwrap(),
            )
            .unwrap();
        crate::test_support::advance_to(&f.store, &f.id, Stage::Finish);
        crate::test_support::force_advance(&f.store, &f.id, None);
        // The dashboard that saw the run finish could not find its log.
        collect_and_store(&f.store, &f.id, &f.settings).unwrap();
        assert_eq!(f.run().usage.unwrap().status, UsageStatus::NotTracked);

        // A dashboard started where the log can be read collects the run once more.
        let mut line: serde_json::Value = serde_json::from_str(&claude_line(
            session,
            0,
            "m",
            "r",
            "m-1",
            (3, 0, 0, 1),
            0,
            false,
        ))
        .unwrap();
        line["timestamp"] = json!(timestamps::iso(f.began + 1_000));
        f.world.write(
            &format!("claude/projects/-w/{session}.jsonl"),
            &[line.to_string()],
        );
        let now = crate::run::updated_now().unwrap();
        // The watching pass leaves done runs alone.
        collect_active(&f.store, &f.settings, now).unwrap();
        assert_eq!(f.run().usage.unwrap().status, UsageStatus::NotTracked);
        // So does a startup long after the run was last updated.
        collect_missed(&f.store, &f.settings, now + 8 * 24 * 60 * 60 * 1000).unwrap();
        assert_eq!(f.run().usage.unwrap().status, UsageStatus::NotTracked);
        collect_missed(&f.store, &f.settings, now).unwrap();
        let usage = f.run().usage.unwrap();
        assert_ne!(usage.status, UsageStatus::NotTracked, "{usage:?}");
        assert_eq!(usage.sessions, [session]);
    }
}

// Making a file unreadable is a Unix permission trick; it is skipped when the tests run as root.
// --- Codex attribution ------------------------------------------------------------------------------

#[test]
fn completed_routed_stage_with_only_coordinator_usage_adds_no_model_warning() {
    let world = World::new();
    let path = world.dir.path().join("runs.json");
    fs::write(&path, json!([{ "id": RUN_A, "title": "task", "gates": [], "project": "/p", "stage": "build", "status": "running",
        "timeline": [{"at": T0, "stage": "build"}],
        "model_routing": {"agent": "claude", "stages": {"build": {"model": "sonnet"}}} }]).to_string()).unwrap();
    let store = crate::run::RunStore::open(&path).unwrap();
    world.write(
        "claude/projects/-w/S1.jsonl",
        &[
            mention(RUN_A),
            claude_line(
                "S1",
                10,
                "m1",
                "r1",
                "claude-opus-5",
                (10, 0, 0, 1),
                0,
                false,
            ),
            claude_line(
                "S1",
                11,
                "m2",
                "r2",
                "claude-sonnet-5",
                (10, 0, 0, 1),
                0,
                false,
            ),
        ],
    );
    let settings = UsageSettings {
        enabled: true,
        roots: world.roots(),
        budget: Duration::from_secs(10),
        settle: Vec::new(),
    };
    collect_and_store(&store, RUN_A, &settings).unwrap();
    assert!(store.get(RUN_A).unwrap().unwrap().run_reports.is_empty());
    crate::test_support::advance_to(&store, RUN_A, Stage::Check);
    // Moving on records the mode and the forced advance; collecting adds nothing to them.
    let advanced = store.get(RUN_A).unwrap().unwrap().run_reports;
    collect_and_store(&store, RUN_A, &settings).unwrap();
    collect_and_store(&store, RUN_A, &settings).unwrap();
    let reopened = crate::run::RunStore::open(&path)
        .unwrap()
        .get(RUN_A)
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(&reopened.run_reports).unwrap(),
        serde_json::to_value(&advanced).unwrap()
    );
}

#[test]
fn a_collection_without_logs_keeps_the_warning_the_kept_usage_supports() {
    let world = World::new();
    let path = world.dir.path().join("runs.json");
    fs::write(&path, json!([{ "id": RUN_A, "title": "task", "gates": [], "project": "/p", "stage": "build", "status": "running",
        "timeline": [{"at": T0, "stage": "build"}],
        "model_routing": {"agent": "claude", "stages": {"build": {"model": "sonnet"}}} }]).to_string()).unwrap();
    let store = crate::run::RunStore::open(&path).unwrap();
    world.write("claude/projects/-w/S1.jsonl", &[mention(RUN_A)]);
    world.write(
        "claude/projects/-w/S1/subagents/agent-a.jsonl",
        &[claude_line(
            "S1",
            10,
            "m1",
            "r1",
            "claude-opus-5",
            (10, 0, 0, 1),
            0,
            true,
        )],
    );
    let settings = UsageSettings {
        enabled: true,
        roots: world.roots(),
        budget: Duration::from_secs(10),
        settle: Vec::new(),
    };
    crate::test_support::advance_to(&store, RUN_A, Stage::Check);
    let warnings = || -> Vec<(String, u64)> {
        let run = store.get(RUN_A).unwrap().unwrap();
        run.run_reports
            .into_iter()
            .filter(|report| report.text.starts_with(crate::routing::WARNING_PREFIX))
            .map(|report| (report.text, report.at))
            .collect()
    };
    collect_and_store(&store, RUN_A, &settings).unwrap();
    let first = warnings();
    assert_eq!(first.len(), 1, "{first:?}");

    fs::remove_dir_all(world.dir.path().join("claude")).unwrap();
    collect_and_store(&store, RUN_A, &settings).unwrap();
    assert_eq!(warnings(), first);
}

#[test]
fn kept_counts_name_every_possible_cause_once_and_replace_the_earlier_note() {
    let world = World::new();
    let target = full_run(RUN_A);
    world.write(
        "claude/projects/-w/S1.jsonl",
        &[
            mention(RUN_A),
            claude_line(
                "S1",
                10,
                "m1",
                "r1",
                "claude-opus-5",
                (10, 0, 0, 1),
                0,
                false,
            ),
        ],
    );
    let mut old = world.collect(&target, std::slice::from_ref(&target));
    let replaced = "the counts kept from an earlier reading are higher than the latest reading found: a session log is no longer available, or its work is now shared with another run";
    old.notes = vec!["an unrelated note".to_string(), replaced.to_string()];
    let fewer = Usage::not_tracked("nothing found", T0);

    let kept = keep_more(Some(&old), fewer.clone());

    assert_eq!(kept.status, UsageStatus::Partial);
    assert_eq!(kept.rows, old.rows);
    let [unrelated, note] = kept.notes.as_slice() else {
        panic!("expected two notes: {:?}", kept.notes);
    };
    assert_eq!(unrelated, "an unrelated note");
    assert_ne!(note, replaced);
    for cause in [
        "no longer available",
        "shared with another run",
        "no longer belongs to this run",
    ] {
        assert!(note.contains(cause), "{note}");
    }
    assert_eq!(keep_more(Some(&kept), fewer).notes, kept.notes);
}

// --- skills ------------------------------------------------------------------------------------------

fn claude_skill_line(at: u64, skill: &str) -> String {
    json!({"type": "assistant", "timestamp": iso(at), "message": {"content": [
        {"type": "text", "text": "SECRET text"},
        {"type": "tool_use", "name": "Skill", "input": {"skill": skill, "args": "SECRET args"}}]}})
    .to_string()
}

fn codex_call_line(at: u64, kind: &str, command: &str) -> String {
    let field = if kind == "custom_tool_call" {
        "input"
    } else {
        "arguments"
    };
    json!({"type": "response_item", "timestamp": iso(at), "payload": {"type": kind, field: command}}).to_string()
}

fn skills_of(usage: &Usage) -> Vec<(Stage, &str)> {
    usage
        .skills
        .iter()
        .map(|s| (s.stage, s.name.as_str()))
        .collect()
}

#[test]
fn claude_skill_calls_are_found_in_the_stage_they_happened() {
    let world = World::new();
    let target = run(
        RUN_A,
        &[(400, "define", None, None), (500, "build", None, None)],
        None,
        &["S1"],
    );
    world.write(
        "claude/projects/-w/S1.jsonl",
        &[
            // The workflow skill is loaded just before the run starts; an older one belongs to other work.
            claude_skill_line(360, "jidoka"),
            claude_skill_line(1, "unrelated"),
            claude_skill_line(550, "plugin:review"),
            claude_skill_line(560, "plugin:review"),
            claude_skill_line(570, "../escape"),
            activity_line("assistant", 580),
        ],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(
        skills_of(&usage),
        vec![
            (Stage::Define, "jidoka"),
            (Stage::Build, "plugin:review"),
            (Stage::Build, "plugin:review"),
        ]
    );
}

#[test]
fn codex_reading_a_skill_file_counts_but_output_and_instructions_do_not() {
    let world = World::new();
    let target = run(
        RUN_A,
        &[(100, "define", None, None), (200, "build", None, None)],
        None,
        &["cdx1"],
    );
    world.write(
        "codex/sessions/2026/11/05/rollout-cdx1.jsonl",
        &[
            codex_meta_line("cdx1", None),
            codex_call_line(150, "custom_tool_call", "cat .agents/skills/jidoka-fast/SKILL.md && ls skills/*/SKILL.md"),
            codex_call_line(250, "function_call", "{\"cmd\":\"sed -n 1,20p /home/u/.codex/skills/rust/SKILL.md\"}"),
            // Editing, listing and searching a skill's file does not load the skill.
            codex_call_line(255, "custom_tool_call", "*** Update File: skills/edited/SKILL.md"),
            codex_call_line(256, "function_call", "{\"cmd\":\"rg -n x skills/searched/SKILL.md\"}"),
            codex_call_line(257, "function_call", "{\"cmd\":\"Get-Content skills\\\\windows\\\\SKILL.md\"}"),
            json!({"type": "response_item", "timestamp": iso(260), "payload": {"type": "custom_tool_call_output",
                "output": "see skills/from-output/SKILL.md"}}).to_string(),
            codex_context("gpt-5"),
        ],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(
        skills_of(&usage),
        vec![
            (Stage::Define, "jidoka-fast"),
            (Stage::Build, "rust"),
            (Stage::Build, "windows"),
        ]
    );
}

#[test]
fn copilot_skill_tool_calls_are_found() {
    let world = World::new();
    let target = run(RUN_A, &[(100, "define", None, None)], None, &["cop-1"]);
    world.write(
        "copilot/session-state/cop-1/events.jsonl",
        &[
            json!({"type": "tool.execution_start", "timestamp": iso(150),
                "data": {"toolName": "skill", "arguments": {"skill": "jidoka-balanced"}}})
            .to_string(),
            json!({"type": "tool.execution_start", "timestamp": iso(160),
                "data": {"toolName": "bash", "arguments": {"skill": "not-a-skill"}}})
            .to_string(),
        ],
    );
    let usage = world.collect(&target, std::slice::from_ref(&target));
    assert_eq!(skills_of(&usage), vec![(Stage::Define, "jidoka-balanced")]);
}

#[test]
fn a_skill_used_while_another_run_shares_the_session_is_not_assigned() {
    let world = World::new();
    let a = run(RUN_A, &[(100, "build", None, None)], None, &["S1"]);
    let b = run(RUN_B, &[(100, "build", None, None)], None, &["S1"]);
    world.write(
        "claude/projects/-w/S1.jsonl",
        &[claude_skill_line(150, "shared")],
    );
    let usage = world.collect(&a, &[a.clone(), b]);
    assert!(usage.skills.is_empty());
}

#[test]
fn a_skill_loaded_before_another_runs_first_stage_is_not_taken_by_the_run_still_active() {
    let world = World::new();
    let a = run(RUN_A, &[(0, "build", None, None)], None, &["S1"]);
    let b = run(RUN_B, &[(400, "define", None, None)], None, &["S1"]);
    world.write(
        "claude/projects/-w/S1.jsonl",
        &[claude_skill_line(380, "jidoka")],
    );
    let usage = world.collect(&a, &[a.clone(), b]);
    assert!(usage.skills.is_empty());
}
