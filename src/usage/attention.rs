//! Input and response boundaries in coordinator session logs. Conversation text is never retained.
use crate::usage::agent_logs::{codex_hit_usage_limit, copilot_hit_usage_limit, timestamp};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Signal {
    /// An agent called its user-input tool.
    Requested,
    /// The agent finished a response; it may be waiting, or may have been interrupted.
    Finished,
    /// The user or the same session resumed work.
    Resumed,
    /// The turn ended at a usage limit; the pause names the reason, so no attention is raised.
    UsageLimit,
}

#[derive(Default)]
struct Parser {
    pending: HashSet<String>,
    /// Claude and Copilot background agents and commands that have not reported back yet.
    background: HashSet<String>,
    codex_sync: HashSet<String>,
    copilot_final: bool,
}

impl Parser {
    /// Forget the background work named by each `<task-id>` in a notification.
    fn finish_background(&mut self, text: &str) {
        for part in text.split("<task-id>").skip(1) {
            if let Some((id, _)) = part.split_once("</task-id>") {
                self.background.remove(id.trim());
            }
        }
    }

    fn claude(&mut self, record: &Value) -> Option<Signal> {
        let message = &record["message"];
        match record["type"].as_str() {
            Some("assistant") => {
                let mut requested = false;
                if let Some(blocks) = message["content"].as_array() {
                    for block in blocks {
                        if block["type"] == "tool_use"
                            && block["name"] == "AskUserQuestion"
                            && let Some(id) = block["id"].as_str()
                        {
                            self.pending.insert(id.to_owned());
                            requested = true;
                        }
                    }
                }
                if requested {
                    Some(Signal::Requested)
                } else if message["stop_reason"] == "end_turn"
                    && self.pending.is_empty()
                    && self.background.is_empty()
                {
                    Some(Signal::Finished)
                } else {
                    None
                }
            }
            Some("user") => {
                let started = &record["toolUseResult"];
                if started["status"] == "async_launched"
                    && let Some(id) = started["agentId"].as_str()
                {
                    self.background.insert(id.to_owned());
                }
                if let Some(id) = started["backgroundTaskId"].as_str() {
                    self.background.insert(id.to_owned());
                }
                if let Some(blocks) = message["content"].as_array() {
                    let answered = blocks.iter().fold(false, |answered, block| {
                        let matched = block["type"] == "tool_result"
                            && block["tool_use_id"]
                                .as_str()
                                .is_some_and(|id| self.pending.remove(id));
                        answered || matched
                    });
                    if blocks.iter().any(|block| block["type"] == "text") {
                        self.pending.clear();
                        Some(Signal::Resumed)
                    } else if answered && self.pending.is_empty() {
                        Some(Signal::Resumed)
                    } else {
                        None
                    }
                } else if let Some(text) = message["content"].as_str() {
                    // Notifications and subagent hand-backs are not the user.
                    if text.contains("<task-notification>") {
                        self.finish_background(text);
                        None
                    } else if text.contains("<agent-message") {
                        None
                    } else {
                        self.pending.clear();
                        Some(Signal::Resumed)
                    }
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn codex(&mut self, record: &Value) -> Option<Signal> {
        let payload = &record["payload"];
        match (record["type"].as_str(), payload["type"].as_str()) {
            (Some("event_msg"), Some("task_started")) => {
                self.pending.clear();
                self.codex_sync.clear();
                Some(Signal::Resumed)
            }
            // A turn that hit the usage limit is left to the pause, which names the reason.
            (Some("event_msg"), Some("task_complete"))
                if self.pending.is_empty() && !codex_hit_usage_limit(payload) =>
            {
                Some(Signal::Finished)
            }
            (Some("response_item"), Some("function_call"))
                if matches!(
                    payload["name"].as_str(),
                    Some("request_user_input" | "request_user_input_async")
                ) =>
            {
                let id = payload["call_id"].as_str()?;
                self.pending.insert(id.to_owned());
                if payload["name"] == "request_user_input" {
                    self.codex_sync.insert(id.to_owned());
                }
                Some(Signal::Requested)
            }
            (Some("response_item"), Some("function_call_output")) => {
                if payload["call_id"]
                    .as_str()
                    .is_some_and(|id| self.codex_sync.remove(id) && self.pending.remove(id))
                    && self.pending.is_empty()
                {
                    Some(Signal::Resumed)
                } else {
                    None
                }
            }
            (Some("response_item"), Some("message")) if payload["role"] == "user" => {
                self.pending.clear();
                self.codex_sync.clear();
                Some(Signal::Resumed)
            }
            _ => None,
        }
    }

    fn copilot(&mut self, record: &Value) -> Option<Signal> {
        let data = &record["data"];
        // A finished background agent is named by the task's tool call; its own `agentId` is on the record.
        if record["type"] == "subagent.completed"
            && let Some(id) = data["toolCallId"].as_str()
        {
            self.background.remove(id);
            return None;
        }
        // Copilot interleaves subagent turns in the coordinator transcript. Their events name
        // an agent or parent tool call; neither their questions nor their turns affect this session.
        if !record["agentId"].is_null()
            || !data["parentToolCallId"].is_null()
            || !data["parentAgentTaskId"].is_null()
        {
            return None;
        }
        match record["type"].as_str() {
            Some("tool.execution_start") if data["toolName"] == "ask_user" => {
                let id = data["toolCallId"].as_str()?;
                self.pending.insert(id.to_owned());
                Some(Signal::Requested)
            }
            Some("tool.execution_start") if data["toolName"] == "task" => {
                if data["arguments"]["mode"] == "background"
                    && let Some(id) = data["toolCallId"].as_str()
                {
                    self.background.insert(id.to_owned());
                }
                None
            }
            // A result that says the work went to the background marks it, whatever the call's mode:
            // a task names its tool call, a shell names itself by `shellId`.
            Some("tool.execution_complete") => {
                let text = data["result"]["content"].as_str()?;
                if text.starts_with("Agent started in background") {
                    self.background
                        .insert(data["toolCallId"].as_str()?.to_owned());
                } else if text.contains("moved to background")
                    || text.contains("started in background with shellId")
                    || text.contains("started in detached background with shellId")
                {
                    let id = data["result"]["structuredContent"]["shellId"]
                        .as_str()
                        .or_else(|| shell_id_in(text))?;
                    self.background.insert(format!("shell:{id}"));
                }
                None
            }
            Some("system.notification") => {
                if let Some(id) = data["kind"]["shellId"].as_str() {
                    self.background.remove(&format!("shell:{id}"));
                }
                None
            }
            Some("human_response.recorded") => {
                if data["toolCallId"]
                    .as_str()
                    .is_some_and(|id| self.pending.remove(id))
                    && self.pending.is_empty()
                {
                    Some(Signal::Resumed)
                } else {
                    None
                }
            }
            Some("user.message") if data["parentAgentTaskId"].is_null() => {
                self.pending.clear();
                self.copilot_final = false;
                Some(Signal::Resumed)
            }
            Some("assistant.message") if data["parentAgentTaskId"].is_null() => {
                self.copilot_final = data["content"].as_str().is_some_and(|s| !s.is_empty())
                    && data["toolRequests"].as_array().is_none_or(Vec::is_empty);
                None
            }
            Some("assistant.turn_end")
                if self.copilot_final && self.pending.is_empty() && self.background.is_empty() =>
            {
                self.copilot_final = false;
                Some(Signal::Finished)
            }
            // Copilot logs the error after the turn ended, so this replaces that turn's `Finished`. An
            // open question stays requested.
            Some("session.error") if self.pending.is_empty() && copilot_hit_usage_limit(record) => {
                self.copilot_final = false;
                Some(Signal::UsageLimit)
            }
            _ => None,
        }
    }
}

/// The shell id in a result such as `<command started in background with shellId: prwait ...`: the
/// word after `shellId: `, up to whitespace or `>`.
fn shell_id_in(text: &str) -> Option<&str> {
    let (_, rest) = text.split_once("shellId: ")?;
    let id = rest.split(|c: char| c.is_whitespace() || c == '>').next()?;
    (!id.is_empty()).then_some(id)
}

/// The signals of one Claude Code coordinator transcript; see [`signals`].
pub(crate) fn claude_signals(text: &str) -> Vec<(u64, Signal)> {
    signals(text, Parser::claude)
}

/// The signals of one Codex coordinator rollout; see [`signals`].
pub(crate) fn codex_signals(text: &str) -> Vec<(u64, Signal)> {
    signals(text, Parser::codex)
}

/// The signals of one Copilot CLI coordinator transcript; see [`signals`].
pub(crate) fn copilot_signals(text: &str) -> Vec<(u64, Signal)> {
    signals(text, Parser::copilot)
}

/// Extract signals from one coordinator transcript in log order, reading each record with the agent's
/// `rule`. The caller must associate each transcript with a run and keep sessions separate. Malformed and
/// untimestamped records are ignored.
fn signals(text: &str, rule: fn(&mut Parser, &Value) -> Option<Signal>) -> Vec<(u64, Signal)> {
    let mut parser = Parser::default();
    text.lines()
        .filter_map(|line| {
            let record: Value = serde_json::from_str(line).ok()?;
            let at = timestamp(record.get("timestamp"))?;
            let signal = rule(&mut parser, &record)?;
            Some((at, signal))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn transcript(records: &[Value]) -> String {
        records
            .iter()
            .enumerate()
            .map(|(i, record)| {
                let mut record = record.clone();
                record["timestamp"] = json!(format!("2026-01-01T00:00:{i:02}Z"));
                record.to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn kinds(read: fn(&str) -> Vec<(u64, Signal)>, records: &[Value]) -> Vec<Signal> {
        read(&transcript(records))
            .into_iter()
            .map(|(_, signal)| signal)
            .collect()
    }

    #[test]
    fn claude_requests_responses_and_unrelated_tool_results() {
        assert_eq!(
            kinds(
                claude_signals,
                &[
                    json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"AskUserQuestion","id":"a"}]}}),
                    json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"other"}]}}),
                    json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a"}]}}),
                    json!({"type":"assistant","message":{"stop_reason":"end_turn"}}),
                    json!({"type":"user","message":{"content":"continue"}}),
                ]
            ),
            [
                Signal::Requested,
                Signal::Resumed,
                Signal::Finished,
                Signal::Resumed
            ]
        );
    }

    fn launched(id: &str) -> Value {
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t"}]},"toolUseResult":{"status":"async_launched","agentId":id}})
    }
    fn command(id: &str) -> Value {
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t"}]},"toolUseResult":{"backgroundTaskId":id}})
    }
    fn notification(id: &str) -> Value {
        json!({"type":"user","message":{"content":format!("<task-notification><task-id>{id}</task-id><status>completed</status></task-notification>")}})
    }
    fn end_turn() -> Value {
        json!({"type":"assistant","message":{"stop_reason":"end_turn"}})
    }

    #[test]
    fn claude_background_agent_and_command_do_not_finish() {
        assert_eq!(
            kinds(
                claude_signals,
                &[
                    launched("a1"),
                    command("c1"),
                    end_turn(),
                    json!({"type":"user","message":{"content":"Another Claude session sent a message: <agent-message from=\"a1\">done</agent-message>"}}),
                    notification("a1"),
                    end_turn(),
                    notification("c1"),
                    end_turn(),
                ]
            ),
            [Signal::Finished]
        );
    }

    #[test]
    fn claude_question_during_background_work_is_requested_and_kept() {
        assert_eq!(
            kinds(
                claude_signals,
                &[
                    launched("a1"),
                    json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"AskUserQuestion","id":"q"}]}}),
                    notification("a1"),
                    end_turn(),
                ]
            ),
            [Signal::Requested]
        );
    }

    #[test]
    fn claude_consumes_all_results_in_one_message() {
        assert_eq!(
            kinds(
                claude_signals,
                &[
                    json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"AskUserQuestion","id":"a"},{"type":"tool_use","name":"AskUserQuestion","id":"b"}]}}),
                    json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a"},{"type":"tool_result","tool_use_id":"b"}]}}),
                    json!({"type":"assistant","message":{"stop_reason":"end_turn"}}),
                ]
            ),
            [Signal::Requested, Signal::Resumed, Signal::Finished]
        );
    }

    #[test]
    fn codex_async_tool_output_does_not_resume() {
        assert_eq!(
            kinds(
                codex_signals,
                &[
                    json!({"type":"event_msg","payload":{"type":"task_started"}}),
                    json!({"type":"response_item","payload":{"type":"function_call","name":"request_user_input_async","call_id":"a"}}),
                    json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"a"}}),
                    json!({"type":"event_msg","payload":{"type":"task_complete"}}),
                    json!({"type":"event_msg","payload":{"type":"task_started"}}),
                    json!({"type":"event_msg","payload":{"type":"task_complete"}}),
                ]
            ),
            [
                Signal::Resumed,
                Signal::Requested,
                Signal::Resumed,
                Signal::Finished
            ]
        );
    }

    #[test]
    fn codex_matching_synchronous_answer_and_user_message_resume() {
        assert_eq!(
            kinds(
                codex_signals,
                &[
                    json!({"type":"response_item","payload":{"type":"function_call","name":"request_user_input","call_id":"a"}}),
                    json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"other"}}),
                    json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"a"}}),
                    json!({"type":"response_item","payload":{"type":"function_call","name":"request_user_input_async","call_id":"b"}}),
                    json!({"type":"response_item","payload":{"type":"message","role":"user"}}),
                ]
            ),
            [
                Signal::Requested,
                Signal::Resumed,
                Signal::Requested,
                Signal::Resumed
            ]
        );
    }

    #[test]
    fn copilot_matches_human_response_and_final_turn() {
        assert_eq!(
            kinds(
                copilot_signals,
                &[
                    json!({"type":"tool.execution_start","data":{"toolName":"ask_user","toolCallId":"a"}}),
                    json!({"type":"human_response.recorded","data":{"toolCallId":"other"}}),
                    json!({"type":"human_response.recorded","data":{"toolCallId":"a"}}),
                    json!({"type":"assistant.message","data":{"content":"question?","toolRequests":[]}}),
                    json!({"type":"assistant.turn_end","data":{}}),
                    json!({"type":"user.message","data":{"content":"answer"}}),
                ]
            ),
            [
                Signal::Requested,
                Signal::Resumed,
                Signal::Finished,
                Signal::Resumed
            ]
        );
    }

    #[test]
    fn copilot_open_question_stays_requested_over_a_usage_limit_error() {
        assert_eq!(
            kinds(
                copilot_signals,
                &[
                    json!({"type":"tool.execution_start","data":{"toolName":"ask_user","toolCallId":"q"}}),
                    json!({"type":"session.error","data":{"errorType":"quota"}}),
                ]
            ),
            [Signal::Requested]
        );
    }

    #[test]
    fn copilot_subagent_events_do_not_change_coordinator_attention() {
        assert_eq!(
            kinds(
                copilot_signals,
                &[
                    json!({"type":"tool.execution_start","data":{"toolName":"ask_user","toolCallId":"coordinator"}}),
                    json!({"type":"user.message","data":{"parentAgentTaskId":"subagent","content":"continue"}}),
                    json!({"type":"tool.execution_start","agentId":"subagent","data":{"toolName":"ask_user","toolCallId":"sub"}}),
                    json!({"type":"assistant.message","agentId":"subagent","data":{"parentToolCallId":"parent","content":"done","toolRequests":[]}}),
                    json!({"type":"assistant.turn_end","agentId":"subagent","data":{"parentToolCallId":"parent"}}),
                    json!({"type":"human_response.recorded","data":{"toolCallId":"sub"}}),
                    json!({"type":"human_response.recorded","data":{"toolCallId":"coordinator"}}),
                    json!({"type":"assistant.message","data":{"content":"done","toolRequests":[]}}),
                    json!({"type":"assistant.turn_end","data":{"parentToolCallId":"parent"}}),
                    json!({"type":"assistant.turn_end","data":{}}),
                ]
            ),
            [Signal::Requested, Signal::Resumed, Signal::Finished]
        );
    }

    fn final_turn() -> [Value; 2] {
        [
            json!({"type":"assistant.message","data":{"content":"waiting","toolRequests":[]}}),
            json!({"type":"assistant.turn_end","data":{}}),
        ]
    }

    #[test]
    fn copilot_background_task_defers_finished_until_it_completes() {
        let mut records = vec![
            json!({"type":"tool.execution_start","data":{"toolCallId":"t1","toolName":"task","arguments":{"mode":"background"}}}),
            json!({"type":"tool.execution_complete","data":{"toolCallId":"t1","success":true,"result":{"content":"Agent started in background with agent_id: a1."}}}),
        ];
        records.extend(final_turn());
        records
            .push(json!({"type":"subagent.completed","agentId":"a1","data":{"toolCallId":"t1"}}));
        records.extend(final_turn());
        assert_eq!(kinds(copilot_signals, &records), [Signal::Finished]);
    }

    #[test]
    fn copilot_background_shell_defers_finished_until_it_completes() {
        let mut records = vec![
            json!({"type":"tool.execution_complete","data":{"toolCallId":"s1","success":true,"result":{"content":"<command with shellId: 41 moved to background by the user.>","structuredContent":{"shellId":"41"}}}}),
        ];
        records.extend(final_turn());
        records.push(json!({"type":"system.notification","data":{"kind":{"type":"shell_completed","shellId":"41","exitCode":0}}}));
        records.extend(final_turn());
        assert_eq!(kinds(copilot_signals, &records), [Signal::Finished]);
    }

    #[test]
    fn copilot_task_without_mode_defers_finished_when_the_result_says_background() {
        let mut records = vec![
            json!({"type":"tool.execution_start","data":{"toolCallId":"t1","toolName":"task","arguments":{}}}),
            json!({"type":"tool.execution_complete","data":{"toolCallId":"t1","success":true,"result":{"content":"Agent started in background with agent_id: a1. You'll be notified."}}}),
        ];
        records.extend(final_turn());
        records
            .push(json!({"type":"subagent.completed","agentId":"a1","data":{"toolCallId":"t1"}}));
        records.extend(final_turn());
        assert_eq!(kinds(copilot_signals, &records), [Signal::Finished]);
    }

    #[test]
    fn copilot_synchronous_task_still_finishes() {
        let mut records = vec![
            json!({"type":"tool.execution_start","data":{"toolCallId":"t1","toolName":"task","arguments":{}}}),
            json!({"type":"tool.execution_complete","data":{"toolCallId":"t1","success":true,"result":{"content":"All done."}}}),
        ];
        records.extend(final_turn());
        assert_eq!(kinds(copilot_signals, &records), [Signal::Finished]);
    }

    #[test]
    fn copilot_async_shell_defers_finished_until_it_completes() {
        let mut records = vec![
            json!({"type":"tool.execution_complete","data":{"toolCallId":"s1","success":true,"result":{"content":"<command started in background with shellId: prwait. Wait for it.>","structuredContent":{"shellId":"prwait"}}}}),
        ];
        records.extend(final_turn());
        records.push(json!({"type":"system.notification","data":{"kind":{"type":"shell_completed","shellId":"prwait","exitCode":0}}}));
        records.extend(final_turn());
        assert_eq!(kinds(copilot_signals, &records), [Signal::Finished]);
    }

    #[test]
    fn copilot_detached_shell_id_is_read_from_the_text() {
        let mut records = vec![
            json!({"type":"tool.execution_complete","data":{"toolCallId":"s1","success":true,"result":{"content":"<command started in detached background with shellId: d7>"}}}),
        ];
        records.extend(final_turn());
        records.push(json!({"type":"system.notification","data":{"kind":{"type":"shell_detached_completed","shellId":"d7"}}}));
        records.extend(final_turn());
        assert_eq!(kinds(copilot_signals, &records), [Signal::Finished]);
    }

    #[test]
    fn copilot_ask_user_is_requested_while_background_work_runs() {
        assert_eq!(
            kinds(
                copilot_signals,
                &[
                    json!({"type":"tool.execution_start","data":{"toolCallId":"t1","toolName":"task","arguments":{"mode":"background"}}}),
                    json!({"type":"tool.execution_start","data":{"toolName":"ask_user","toolCallId":"q"}}),
                ]
            ),
            [Signal::Requested]
        );
    }

    #[test]
    fn ignores_bad_lines_and_unfinished_copilot_messages() {
        assert!(codex_signals("bad json\n{\"type\":\"event_msg\"}").is_empty());
        assert!(kinds(copilot_signals, &[
            json!({"type":"assistant.message","data":{"content":"working","toolRequests":[{"name":"shell"}]}}),
            json!({"type":"assistant.turn_end","data":{}}),
        ]).is_empty());
    }
}
