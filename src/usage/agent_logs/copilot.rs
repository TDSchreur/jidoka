//! The Copilot CLI adapter: `session-state/<session>/events.jsonl`. Subagents write into the same file, and
//! their usage records carry the `sub-agent` initiator. Only the session's own commands claim a run: a
//! command whose call has a `sub-agent` usage record does not.

use super::*;

/// The Copilot CLI adapter.
pub(crate) struct CopilotLogs;

impl AgentLogs for CopilotLogs {
    fn agent(&self) -> Agent {
        Agent::Copilot
    }

    fn log_folder(&self) -> &'static str {
        "session-state"
    }

    fn read(
        &self,
        root: &Path,
        window: &RunWindow,
        logs: &mut ParsedLogs,
        deadline: Instant,
        limits: ReadLimits,
    ) -> LogRead {
        read_copilot(root, window, logs, deadline, limits)
    }
}

/// The tool calls of one `assistant.message`.
#[derive(Default)]
struct Calls {
    commands: Vec<ShellCommand>,
    other_tool: bool,
    ids: Vec<String>,
    /// The run ids its commands name, kept until the usage record says who made the call.
    claims: HashSet<String>,
    /// The run ids its commands drive, which make a sub-agent the run's coordinator.
    drives: HashSet<String>,
}

/// The only longer cache lifetime Anthropic offers, as Copilot's `cacheTtlSeconds` writes it.
const ONE_HOUR_SECONDS: u64 = 3600;

/// The tokens of a Copilot `usage` object, or `None` when it reports neither input nor output. Copilot
/// counts cache reads and writes inside `inputTokens`; both are taken out of input. Reasoning tokens are part
/// of output. A Claude model's record with a one-hour `cacheTtlSeconds` wrote all its cache with that
/// lifetime.
fn copilot_tokens(usage: &Value) -> Option<Tokens> {
    let (input, read, write, output) = (
        count(usage.get("inputTokens")),
        count(usage.get("cacheReadTokens")),
        count(usage.get("cacheWriteTokens")),
        count(usage.get("outputTokens")),
    );
    if input.is_none() && output.is_none() {
        return None;
    }
    let one_hour = model_name(&usage["model"]).is_some_and(|model| model.starts_with("claude-"))
        && count(usage.get("cacheTtlSeconds")) == Some(ONE_HOUR_SECONDS);
    Some(Tokens {
        input: input.map(|n| {
            n.saturating_sub(read.unwrap_or(0))
                .saturating_sub(write.unwrap_or(0))
        }),
        cache_read: read,
        cache_write: write,
        cache_write_1h: write.filter(|_| one_hour),
        output,
        reasoning: count(usage.get("reasoningTokens")),
    })
}

/// The skills a Copilot log shows used: `skill` tool calls.
fn copilot_skills(text: &str) -> Vec<(u64, String)> {
    let mut skills = Vec::new();
    for line in text
        .lines()
        .filter(|line| line.contains("\"tool.execution_start\""))
    {
        let Ok(data) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if data["type"] != "tool.execution_start" || data["data"]["toolName"] != "skill" {
            continue;
        }
        if let (Some(ts), Some(name)) = (
            timestamp(data.get("timestamp")),
            data["data"]["arguments"]["skill"]
                .as_str()
                .and_then(skill_name),
        ) {
            skills.push((ts, name));
        }
    }
    skills
}

/// The pauses and the moments of activity in a Copilot log; only kinds and timestamps are kept. A
/// compaction is a `session.compaction_start` event, a usage limit a `session.error` for a quota or rate
/// limit; the session's own user and assistant messages are activity. Subagent events carry an `agentId`
/// and do not count.
fn copilot_pauses(text: &str) -> (Vec<(PauseKind, u64)>, Vec<u64>) {
    let (mut pauses, mut activity) = (Vec::new(), Vec::new());
    for line in text.lines().filter(|line| {
        line.contains("\"session.compaction_start\"")
            || line.contains("\"session.error\"")
            || line.contains("\"user.message\"")
            || line.contains("\"assistant.message\"")
    }) {
        let Ok(data) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if !data["agentId"].is_null() {
            continue;
        }
        let Some(ts) = timestamp(data.get("timestamp")) else {
            continue;
        };
        match data["type"].as_str() {
            Some("session.compaction_start") => pauses.push((PauseKind::Compaction, ts)),
            Some("user.message" | "assistant.message") => activity.push(ts),
            _ if copilot_hit_usage_limit(&data) => pauses.push((PauseKind::UsageLimit, ts)),
            _ => {}
        }
    }
    (pauses, activity)
}

/// What one `events.jsonl` gave.
#[derive(Default)]
struct CopilotLog {
    responses: Vec<Keyed>,
    /// The run ids that an executed Jidoka command of the session's own, not a subagent's, names. A shell
    /// command can reach the id through a shell variable set to a literal (`id=<id> && jidoka run update $id`),
    /// with variables carried across the commands in order.
    claims: HashSet<String>,
    /// The run ids each sub-agent's commands drive, by its `agentId`; only sub-agents that drive one.
    drives: HashMap<String, HashSet<String>>,
    skipped: Skipped,
}

/// A response with its de-duplication key and the `agentId` of the sub-agent that made it.
struct Keyed {
    key: String,
    agent: Option<String>,
    response: Response,
}

/// One `session.usage_record`, before it is joined to its message.
struct Record {
    key: String,
    call: Option<String>,
    ts: u64,
    model: String,
    effort: Option<String>,
    tokens: Tokens,
    subagent: bool,
    work_start: u64,
    /// The `agentId` of a sub-agent record.
    agent: Option<String>,
}

/// Gives each usage record the tool calls of its message and the size of their results.
fn join_calls(
    records: Vec<Record>,
    calls: &HashMap<String, Calls>,
    results: &HashMap<String, u64>,
    session: &str,
) -> Vec<Keyed> {
    let mut responses = Vec::new();
    for record in records {
        // A record with no message is not known to have made no tool call.
        let message = record.call.as_ref().and_then(|call| calls.get(call));
        let sizes: Option<Vec<u64>> = message.and_then(|message| {
            message
                .ids
                .iter()
                .map(|id| results.get(id).copied())
                .collect()
        });
        responses.push(Keyed {
            key: record.key,
            agent: record.agent,
            response: Response {
                session: session.to_string(),
                ts: record.ts,
                model: record.model,
                effort: record.effort,
                tokens: record.tokens,
                subagent: record.subagent,
                work_start: record.work_start,
                commands: message.map(|m| m.commands.clone()).unwrap_or_default(),
                other_tool: message.is_some_and(|m| m.other_tool),
                any_tool: message.is_some_and(|m| !m.commands.is_empty() || m.other_tool),
                calls_known: message.is_some(),
                tool_output_bytes: sizes
                    .map(|sizes| sizes.iter().fold(0u64, |a, b| a.saturating_add(*b))),
            },
        });
    }
    responses
}

/// Decides which calls claim and which runs each sub-agent drives. A subagent's commands never claim; only
/// a call whose usage record says `sub-agent` is left out, so a call without a record still claims.
fn settle_subagents(records: &[Record], calls: &HashMap<String, Calls>, log: &mut CopilotLog) {
    let subagent_calls: HashSet<&str> = records
        .iter()
        .filter(|record| record.subagent)
        .filter_map(|record| record.call.as_deref())
        .collect();
    for record in records.iter().filter(|record| record.subagent) {
        let named = record.call.as_ref().and_then(|call| calls.get(call));
        if let (Some(agent), Some(named)) = (&record.agent, named)
            && !named.drives.is_empty()
        {
            let drives = log.drives.entry(agent.clone()).or_default();
            drives.extend(named.drives.iter().cloned());
        }
    }
    for (call, entry) in calls {
        if !subagent_calls.contains(call.as_str()) {
            log.claims.extend(entry.claims.iter().cloned());
        }
    }
}

/// Keeps the tool calls of one `assistant.message` under its call id, for the usage record to claim. Without
/// an id the run ids its commands name are claimed at once.
fn add_message(
    body: &Value,
    ids: &HashSet<&str>,
    variables: &mut Variables,
    calls: &mut HashMap<String, Calls>,
    claims: &mut HashSet<String>,
) {
    let mut message = Calls::default();
    let call = body["apiCallId"].as_str();
    for request in body["toolRequests"].as_array().into_iter().flatten() {
        if let Some(id) = request["toolCallId"].as_str() {
            message.ids.push(id.to_string());
        }
        let shell = match request["name"].as_str() {
            Some("bash") => Some(Shell::Posix),
            Some("powershell") => Some(Shell::PowerShell),
            _ => None,
        };
        let command = shell.and_then(|shell| {
            let text = request["arguments"]["command"].as_str()?;
            Some(ShellCommand::new(shell, text))
        });
        match command {
            Some(command) => {
                let named = named_runs(&command, ids, variables);
                match call {
                    Some(_) => {
                        message.claims.extend(named.claimed);
                        message.drives.extend(named.driven);
                    }
                    None => claims.extend(named.claimed),
                }
                message.commands.push(command);
            }
            None => message.other_tool = true,
        }
    }
    if let Some(call) = call {
        let entry = calls.entry(call.to_string()).or_default();
        entry.commands.extend(message.commands);
        entry.other_tool |= message.other_tool;
        entry.ids.extend(message.ids);
        entry.claims.extend(message.claims);
        entry.drives.extend(message.drives);
    }
}

/// The responses and claims of one log. A response is a `session.usage_record`; the `assistant.message`
/// with the same `apiCallId` (or `accounting.usageId`) holds its tool calls, and each call's `tool.execution_complete` holds its
/// result. Each record also names the effort of its call as `reasoningEffort`.
fn parse_copilot(text: &str, session: &str, ids: &HashSet<&str>) -> CopilotLog {
    let mut log = CopilotLog::default();
    let mut variables = Variables::new();
    let mut calls: HashMap<String, Calls> = HashMap::new();
    let mut results: HashMap<String, u64> = HashMap::new();
    let mut records: Vec<Record> = Vec::new();
    // The first response of each subagent since it was last given work. Reuse of an `agentId` for new work
    // was never observed in real logs.
    let mut work_starts: HashMap<String, u64> = HashMap::new();
    for (number, line) in text.lines().enumerate().filter(|(_, line)| {
        line.contains("\"session.usage_record\"")
            || line.contains("\"assistant.message\"")
            || line.contains("\"tool.execution_complete\"")
            || line.contains("\"user.message\"")
    }) {
        let Ok(data) = serde_json::from_str::<Value>(line) else {
            log.skipped.malformed += 1;
            continue;
        };
        let body = &data["data"];
        match data["type"].as_str() {
            Some("user.message") => {
                if let Some(agent) = data["agentId"].as_str() {
                    work_starts.remove(agent);
                }
            }
            Some("assistant.message") => {
                add_message(body, ids, &mut variables, &mut calls, &mut log.claims);
            }
            Some("tool.execution_complete") => {
                if let (Some(id), content) =
                    (body["toolCallId"].as_str(), &body["result"]["content"])
                    && !content.is_null()
                {
                    results.insert(id.to_string(), result_bytes(content));
                }
            }
            Some("session.usage_record") => {
                let usage = &body["usage"];
                let (Some(model), Some(ts), Some(tokens)) = (
                    model_name(&usage["model"]),
                    timestamp(data.get("timestamp")),
                    copilot_tokens(usage),
                ) else {
                    log.skipped.unusable += 1;
                    continue;
                };
                // Newer Copilot CLI versions leave out `apiCallId` and put the same ID in `accounting.usageId`.
                let call = [&usage["apiCallId"], &usage["accounting"]["usageId"]]
                    .into_iter()
                    .find_map(|id| id.as_str().filter(|id| !id.is_empty()));
                let event = data["id"].as_str().filter(|id| !id.is_empty());
                let key = match (call, event) {
                    (Some(call), _) => format!("copilot|call|{call}"),
                    (None, Some(event)) => format!("copilot|event|{event}"),
                    (None, None) => {
                        log.skipped.unidentified += 1;
                        format!("copilot|line|{session}|{number}")
                    }
                };
                let agent = data["agentId"].as_str().map(str::to_string);
                let work_start = match &agent {
                    Some(agent) => *work_starts.entry(agent.clone()).or_insert(ts),
                    None => ts,
                };
                records.push(Record {
                    key,
                    work_start,
                    call: call.map(str::to_string),
                    ts,
                    model,
                    effort: effort_name(&usage["reasoningEffort"]),
                    tokens,
                    subagent: usage["initiator"] == "sub-agent",
                    agent,
                });
            }
            _ => {}
        }
    }
    settle_subagents(&records, &calls, &mut log);
    log.responses = join_calls(records, &calls, &results, session);
    log
}

/// The run ids in `ids` that the commands of a Copilot log name.
#[cfg(test)]
pub(super) fn copilot_claims(text: &str, ids: &HashSet<&str>) -> HashSet<String> {
    parse_copilot(text, "", ids).claims
}

/// One parsed `events.jsonl`.
#[derive(Default)]
pub(super) struct CopilotFile {
    log: CopilotLog,
    markers: Markers,
}

impl CopilotFile {
    /// Parses a session's log. It stays empty when no run in `ids` can claim the session, so unclaimed
    /// sessions cost no memory.
    fn parse(
        text: &str,
        session: &str,
        ids: &HashSet<&str>,
        recorded: &HashSet<&str>,
    ) -> CopilotFile {
        let log = parse_copilot(text, session, ids);
        if log.claims.is_empty() && !recorded.contains(session) {
            return CopilotFile::default();
        }
        let (pauses, activity) = copilot_pauses(text);
        let markers = Markers {
            pauses,
            activity,
            attention: crate::usage::attention::copilot_signals(text),
            skills: copilot_skills(text),
        };
        CopilotFile { log, markers }
    }

    /// The responses and their keys, as the runs of `window` see them.
    fn responses(&self, window: &RunWindow) -> Vec<(String, Response)> {
        let responses = self.log.responses.iter().map(|keyed| {
            // A sub-agent whose calls drive a run (change its state; a read such as `run inspect` does not)
            // is that run's coordinator (a plan step agent): its records are not subagent usage, although
            // its commands still do not claim the session.
            let own_run = keyed
                .agent
                .as_ref()
                .and_then(|agent| self.log.drives.get(agent))
                .is_some_and(|drives| window.names_any(drives));
            let mut response = keyed.response.clone();
            response.subagent &= !own_run;
            (keyed.key.clone(), response)
        });
        responses.collect()
    }
}

/// What is kept of a session that belongs to a run, until the responses are de-duplicated.
struct Kept {
    id: String,
    claims: HashSet<String>,
    markers: Markers,
}

/// Reads the Copilot sessions under `root`: every session that executed a Jidoka command naming a run in the
/// window, or was recorded for one.
fn read_copilot(
    root: &Path,
    window: &RunWindow,
    logs: &mut ParsedLogs,
    deadline: Instant,
    limits: ReadLimits,
) -> LogRead {
    let mut out = LogRead {
        root_found: root.is_dir(),
        ..LogRead::default()
    };
    if !out.root_found {
        return out;
    }
    let mut pass = ReadPass::new(window, deadline, limits);
    // The reading flags and notes of the shared helpers; moved into `out` at the end.
    let mut state = ReadResult::default();
    // A response that two logs hold (a resumed session copies its history) counts once.
    let mut seen: BTreeMap<String, Response> = BTreeMap::new();
    let mut sessions: Vec<Kept> = Vec::new();
    for dir in sub_dirs(root) {
        let session = dir.file_name().to_string_lossy().into_owned();
        let path = dir.path().join("events.jsonl");
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            continue;
        }
        if pass.over_limit(&mut state) {
            break;
        }
        if pass.stale(&path) {
            continue;
        }
        let parse = |text: &str| CopilotFile::parse(text, &session, &logs.ids, &logs.recorded);
        let Some(file) = pass.load(&path, &session, &mut logs.copilot, parse, &mut state) else {
            continue;
        };
        let parsed = &file.log;
        let claims = window.claims_in(&parsed.claims);
        if claims.is_empty() && !window.recorded.contains(session.as_str()) {
            continue;
        }
        if !plain_id(&session) {
            continue;
        }
        skipped_notes(
            "Copilot",
            &session,
            &parsed.skipped,
            parsed.responses.is_empty(),
            &mut state.notes,
        );
        for (key, response) in file.responses(window) {
            match seen.get_mut(&key) {
                Some(existing) => merge_repeat(existing, &response),
                None => {
                    seen.insert(key, response);
                }
            }
        }
        sessions.push(Kept {
            id: session,
            claims,
            markers: file.markers.clone(),
        });
    }
    let mut by_session: BTreeMap<String, Vec<Response>> = BTreeMap::new();
    for response in seen.into_values() {
        by_session
            .entry(response.session.clone())
            .or_default()
            .push(response);
    }
    for Kept {
        id,
        claims,
        markers:
            Markers {
                mut pauses,
                mut activity,
                attention,
                mut skills,
            },
    } in sessions
    {
        let mut responses = by_session.remove(&id).unwrap_or_default();
        responses.sort_by_key(|response| response.ts);
        skills.sort();
        skills.dedup();
        pauses.sort_by_key(|(_, at)| *at);
        activity.sort_unstable();
        activity.dedup();
        out.sessions.push(LogSession {
            id,
            has_subagent_logs: responses.iter().any(|response| response.subagent),
            claims,
            responses,
            pauses,
            activity,
            attention,
            skills,
        });
    }
    out.notes = state.notes;
    out.timed_out = state.timed_out;
    out.truncated = state.truncated;
    out
}
