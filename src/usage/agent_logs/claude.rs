//! The Claude Code adapter: transcripts under `projects/<slug>/<session>.jsonl` and the subagent transcripts in
//! `<session>/subagents/`.

use super::*;

/// The Claude Code adapter.
pub(crate) struct ClaudeLogs;

impl AgentLogs for ClaudeLogs {
    fn agent(&self) -> Agent {
        Agent::Claude
    }

    fn log_folder(&self) -> &'static str {
        "projects"
    }

    fn read(
        &self,
        root: &Path,
        window: &RunWindow,
        logs: &mut ParsedLogs,
        deadline: Instant,
        limits: ReadLimits,
    ) -> LogRead {
        read_claude(root, window, logs, deadline, limits)
    }
}

/// What one Claude Code log file gave. Lines that looked like a response but could not be used are
/// counted, so the notes can say so instead of silently looking complete.
#[derive(Clone, Default)]
struct ClaudeLog {
    /// Responses by key; Claude Code writes one per content block, so a response counts once.
    responses: BTreeMap<String, Response>,
    /// The run ids its executed commands name. A subagent file's are not added to the session's claims by the
    /// caller.
    claims: HashSet<String>,
    /// The run ids its executed commands drive (change the state of). For a subagent file they show that it
    /// is a run's own coordinator.
    drives: HashSet<String>,
    skipped: Skipped,
}

/// Which response's script tool call the virtual lines of one log belong to.
///
/// A `REPL` script logs the tools it calls as virtual lines. They follow the script's result when it returns
/// directly, and the delivery of its outcome (a `Poll` result or a `poll_events` attachment) when it detached.
#[derive(Default)]
struct Scripts {
    /// The response that made each script call, by the call's id.
    calls: HashMap<String, String>,
    /// The response that made each detached script's call, by the number the script got.
    detached: HashMap<u64, String>,
    /// The ids of the `Poll` calls, whose results are deliveries.
    polls: HashSet<String>,
    /// The response of the script whose virtual lines follow, when the log says which.
    current: Option<String>,
    /// The latest response that called a script.
    latest: Option<String>,
}

impl Scripts {
    /// Remembers the script and `Poll` calls the response `key` made.
    fn called(&mut self, key: &str, calls: &ToolCalls) {
        for id in &calls.script_ids {
            self.calls.insert(id.clone(), key.to_string());
            self.latest = Some(key.to_string());
        }
        self.polls.extend(calls.poll_ids.iter().cloned());
    }

    /// Reads which script's virtual lines follow a line: its script results and its deliveries. The output
    /// of other tools is never read as a delivery.
    fn follow(&mut self, data: &Value, blocks: &[Value]) {
        for block in blocks.iter().filter(|b| b["type"] == "tool_result") {
            let Some(id) = block["tool_use_id"].as_str() else {
                continue;
            };
            let content = &block["content"];
            if self.polls.contains(id) {
                self.delivered(texts(content));
            } else if let Some(key) = self.calls.get(id) {
                match texts(content).find_map(dispatched_number) {
                    Some(number) => {
                        self.detached.insert(number, key.clone());
                    }
                    None => self.current = Some(key.clone()),
                }
            }
        }
        let attachment = &data["attachment"];
        if data["type"] == "attachment"
            && attachment["type"] == "poll_events"
            && let Some(envelopes) = attachment["envelopes"].as_array()
        {
            self.delivered(envelopes.iter().filter_map(Value::as_str));
        }
    }

    /// Follows the script a delivery reports on. The log does not say which virtual line belongs to which
    /// event, so with several events (rare) the last one's script gets them all.
    fn delivered<'a>(&mut self, texts: impl Iterator<Item = &'a str>) {
        if let Some(number) = texts.flat_map(outcome_numbers).last() {
            self.current = self.detached.get(&number).cloned();
        }
    }

    /// The response a virtual line belongs to. Newer logs name the script call on the line itself.
    fn owner(&self, data: &Value) -> Option<&String> {
        data["ranByToolUseId"]
            .as_str()
            .and_then(|id| self.calls.get(id))
            .or(self.current.as_ref())
            .or(self.latest.as_ref())
    }
}

/// The texts of a tool result's content, which is a string or a list of blocks.
fn texts(content: &Value) -> impl Iterator<Item = &str> {
    let blocks = content.as_array().map_or(&[][..], Vec::as_slice);
    content
        .as_str()
        .into_iter()
        .chain(blocks.iter().filter_map(|block| block["text"].as_str()))
}

/// The number in the result of a script that detached: `(dispatched #N)`.
fn dispatched_number(text: &str) -> Option<u64> {
    text.strip_prefix("(dispatched #")?
        .split_once(')')?
        .0
        .parse()
        .ok()
}

/// The script numbers of the outcome events in a delivery. Script output has its `<` escaped, so a literal
/// `<event` is a real header.
fn outcome_numbers(text: &str) -> impl Iterator<Item = u64> {
    text.split("<event ").skip(1).filter_map(|event| {
        let (header, _) = event.split_once('>')?;
        if !header.contains(r#"kind="repl-eval""#) {
            return None;
        }
        let (_, number) = header.split_once(r#" eval=""#)?;
        number.split_once('"')?.0.parse().ok()
    })
}

/// The tool calls of one Claude Code line.
struct ToolCalls {
    /// The shell commands.
    commands: Vec<ShellCommand>,
    /// The ids of the calls, to match their results.
    ids: Vec<String>,
    /// The ids among them of script tool calls, and of the calls that wait for their outcomes.
    script_ids: Vec<String>,
    poll_ids: Vec<String>,
    any_tool: bool,
    other_tool: bool,
}

/// The tool calls in a line's content blocks. When `claiming`, the run ids their shell commands name are
/// added to `claims`, and those they drive to `drives`.
fn tool_calls(
    blocks: &[Value],
    claiming: bool,
    claims: &mut HashSet<String>,
    drives: &mut HashSet<String>,
    ids: &HashSet<&str>,
    variables: &mut Variables,
) -> ToolCalls {
    let mut calls = ToolCalls {
        commands: Vec::new(),
        ids: Vec::new(),
        script_ids: Vec::new(),
        poll_ids: Vec::new(),
        any_tool: false,
        other_tool: false,
    };
    for block in blocks.iter().filter(|b| b["type"] == "tool_use") {
        calls.any_tool = true;
        let name = block["name"].as_str();
        if let Some(id) = block["id"].as_str() {
            calls.ids.push(id.to_string());
            match name {
                Some("REPL") => calls.script_ids.push(id.to_string()),
                Some("Poll") => calls.poll_ids.push(id.to_string()),
                _ => {}
            }
        }
        // Running a script and waiting for it are not work of their own; the calls inside the script are.
        if matches!(name, Some("REPL" | "Poll")) {
            continue;
        }
        let shell = match name {
            Some("Bash") => Some(Shell::Posix),
            Some("PowerShell") => Some(Shell::PowerShell),
            _ => None,
        };
        let command = shell.and_then(|shell| {
            let text = block["input"]["command"].as_str()?;
            Some(ShellCommand::new(shell, text))
        });
        match command {
            Some(command) => {
                if claiming {
                    let named = named_runs(&command, ids, variables);
                    claims.extend(named.claimed);
                    drives.extend(named.driven);
                }
                calls.commands.push(command);
            }
            None => calls.other_tool = true,
        }
    }
    calls
}

/// Counts a line's tool calls for a response.
fn add_calls(response: &mut Response, calls: ToolCalls) {
    response.commands.extend(calls.commands);
    response.other_tool |= calls.other_tool;
    response.any_tool |= calls.any_tool;
}

/// Adds the size of each tool result to the response that made the call, which `owners` names.
fn add_result_bytes(
    blocks: &[Value],
    owners: &mut HashMap<String, String>,
    responses: &mut BTreeMap<String, Response>,
) {
    for block in blocks.iter().filter(|b| b["type"] == "tool_result") {
        if let Some(key) = block["tool_use_id"]
            .as_str()
            .and_then(|id| owners.remove(id))
            && let Some(response) = responses.get_mut(&key)
        {
            response.tool_output_bytes = Some(
                response
                    .tool_output_bytes
                    .unwrap_or(0)
                    .saturating_add(result_bytes(&block["content"])),
            );
        }
    }
}

/// The responses and claims of one Claude Code log file. `input_tokens` excludes the cache; thinking tokens
/// are inside `output_tokens`. A usage-limit message and a virtual line (a tool called from inside a script
/// tool) carry zero usage under a made-up model: they are not responses. A virtual line's calls were still
/// executed, so they can claim a run and count for the response that called the script.
fn parse_claude(text: &str, session: &str, subagent_file: bool, ids: &HashSet<&str>) -> ClaudeLog {
    let mut parsed = ClaudeLog::default();
    let mut variables = Variables::new();
    // In a subagent transcript: the first response since the coordinator last gave the subagent work.
    let mut work_start = None;
    // Which response made the call a result answers; each call's result counts once.
    let mut owners: HashMap<String, String> = HashMap::new();
    let mut scripts = Scripts::default();
    for (number, line) in text.lines().enumerate().filter(|(_, line)| {
        line.contains("\"usage\"")
            || line.contains("\"tool_result\"")
            || line.contains("\"coordinator\"")
            || line.contains("repl-eval")
    }) {
        let Ok(data) = serde_json::from_str::<Value>(line) else {
            parsed.skipped.malformed += 1;
            continue;
        };
        // A prompt from the coordinator to a running or finished subagent starts new work.
        if subagent_file && data["type"] == "user" && data["origin"]["kind"] == "coordinator" {
            work_start = None;
        }
        let subagent = subagent_file || data["isSidechain"].as_bool() == Some(true);
        let message = &data["message"];
        let blocks = message["content"].as_array().map_or(&[][..], Vec::as_slice);
        add_result_bytes(blocks, &mut owners, &mut parsed.responses);
        scripts.follow(&data, blocks);
        // A subagent file's own commands are collected too; `read_claude` does not add them to the session.
        let calls = tool_calls(
            blocks,
            subagent_file || !subagent,
            &mut parsed.claims,
            &mut parsed.drives,
            ids,
            &mut variables,
        );
        if data["isVirtual"].as_bool() == Some(true) {
            if let Some(key) = scripts.owner(&data)
                && let Some(response) = parsed.responses.get_mut(key)
            {
                add_calls(response, calls);
            }
            continue;
        }
        let usage = &message["usage"];
        // Another kind of line that mentions "usage", such as a task's totals, is not a response either.
        if data["isApiErrorMessage"].as_bool() == Some(true) || !usage.is_object() {
            continue;
        }
        let (Some(model), Some(ts)) = (
            model_name(&message["model"]),
            timestamp(data.get("timestamp")),
        ) else {
            parsed.skipped.unusable += 1;
            continue;
        };
        let tokens = Tokens {
            input: count(usage.get("input_tokens")),
            cache_read: count(usage.get("cache_read_input_tokens")),
            cache_write: count(usage.get("cache_creation_input_tokens")),
            cache_write_1h: count(usage.pointer("/cache_creation/ephemeral_1h_input_tokens")),
            output: count(usage.get("output_tokens")),
            reasoning: count(usage.pointer("/output_tokens_details/thinking_tokens")),
        };
        if tokens.input.is_none() && tokens.output.is_none() {
            parsed.skipped.unusable += 1;
            continue;
        }
        let key = match message["id"].as_str().or(data["uuid"].as_str()) {
            Some(id) => format!("claude|{id}|{}", data["requestId"].as_str().unwrap_or("")),
            None => {
                parsed.skipped.unidentified += 1;
                format!("claude|{session}|line {number}")
            }
        };
        let response = parsed
            .responses
            .entry(key.clone())
            .or_insert_with(|| Response {
                session: session.to_string(),
                ts,
                model,
                effort: effort_name(&data["effort"]),
                tokens: Tokens::default(),
                subagent,
                // A subagent's line in the main transcript does not say which work it belongs to.
                work_start: if subagent_file {
                    *work_start.get_or_insert(ts)
                } else {
                    ts
                },
                commands: Vec::new(),
                other_tool: false,
                any_tool: false,
                calls_known: true,
                tool_output_bytes: Some(0),
            });
        merge_largest(&mut response.tokens, &tokens);
        for id in &calls.ids {
            owners.insert(id.clone(), key.clone());
        }
        scripts.called(&key, &calls);
        add_calls(response, calls);
    }
    parsed
}

/// The pause markers and the moments of activity in a Claude Code transcript; only timestamps are kept.
/// A usage limit is an assistant line flagged `isApiErrorMessage` with error `rate_limit`; a compaction is
/// a `compact_boundary` system line. Other lines of the user or the assistant are activity, except an
/// error message and the summary a compaction writes.
fn claude_pauses(text: &str, parsed: &mut Markers) {
    for line in text.lines().filter(|line| {
        line.contains("\"type\":\"user\"")
            || line.contains("\"type\":\"assistant\"")
            || line.contains("compact_boundary")
    }) {
        let Ok(data) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(ts) = timestamp(data.get("timestamp")) else {
            continue;
        };
        match data["type"].as_str() {
            Some("system") if data["subtype"].as_str() == Some("compact_boundary") => {
                parsed.pauses.push((PauseKind::Compaction, ts));
            }
            Some("assistant") if data["isApiErrorMessage"].as_bool() == Some(true) => {
                if data["error"].as_str() == Some("rate_limit") {
                    parsed.pauses.push((PauseKind::UsageLimit, ts));
                }
            }
            Some("user" | "assistant") if data["isCompactSummary"].as_bool() != Some(true) => {
                parsed.activity.push(ts);
            }
            _ => {}
        }
    }
}

/// The skills a Claude Code transcript shows used: assistant `Skill` tool calls. Only names and times are kept.
fn claude_skills(text: &str, parsed: &mut Markers) {
    for line in text.lines().filter(|line| line.contains("\"Skill\"")) {
        let Ok(data) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let (Some(ts), Some(content)) = (
            timestamp(data.get("timestamp")),
            data["message"]["content"].as_array(),
        ) else {
            continue;
        };
        for call in content
            .iter()
            .filter(|c| c["type"] == "tool_use" && c["name"] == "Skill")
        {
            if let Some(name) = call["input"]["skill"].as_str().and_then(skill_name) {
                parsed.skills.push((ts, name));
            }
        }
    }
}

/// One parsed Claude Code log file.
#[derive(Clone, Default)]
pub(super) struct ClaudeFile {
    log: ClaudeLog,
    markers: Markers,
}

impl ClaudeFile {
    /// Parses a session's main transcript. It stays empty when no run in `ids` can claim the session, so
    /// unclaimed sessions cost no memory.
    fn main(
        text: &str,
        session: &str,
        ids: &HashSet<&str>,
        recorded: &HashSet<&str>,
    ) -> ClaudeFile {
        let log = parse_claude(text, session, false, ids);
        if log.claims.is_empty() && !recorded.contains(session) {
            return ClaudeFile::default();
        }
        let mut markers = Markers::default();
        claude_pauses(text, &mut markers);
        claude_skills(text, &mut markers);
        markers.attention = crate::usage::attention::claude_signals(text);
        ClaudeFile { log, markers }
    }

    /// Parses the transcript of one of the session's subagents, whose attention signals do not count.
    fn subagent(text: &str, session: &str, ids: &HashSet<&str>) -> ClaudeFile {
        let mut markers = Markers::default();
        claude_pauses(text, &mut markers);
        claude_skills(text, &mut markers);
        ClaudeFile {
            log: parse_claude(text, session, true, ids),
            markers,
        }
    }
}

/// Reads the Claude Code logs under `root`: every session that executed a Jidoka command naming a run in
/// the window, or was recorded for one, together with the logs of its subagents.
#[expect(
    clippy::too_many_lines,
    reason = "walks the session folders, parses each log with its subagents and merges the responses in one pass"
)]
fn read_claude(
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
    // A response that two session files hold (a resumed session copies its history) counts once.
    let mut seen: BTreeMap<String, Response> = BTreeMap::new();
    let mut kept: BTreeMap<String, Markers> = BTreeMap::new();
    let mut claims: BTreeMap<String, (HashSet<String>, bool)> = BTreeMap::new();
    'logs: for slug in sub_dirs(root) {
        for file in files_in(&slug.path()) {
            let path = file.path();
            let Some(stem) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".jsonl"))
                .map(str::to_string)
            else {
                continue;
            };
            if pass.over_limit(&mut state) {
                break 'logs;
            }
            if pass.stale(&path) {
                continue;
            }
            let parse = |text: &str| ClaudeFile::main(text, &stem, &logs.ids, &logs.recorded);
            let Some(main) = pass.load(&path, &stem, &mut logs.claude, parse, &mut state) else {
                continue;
            };
            let session_claims = window.claims_in(&main.log.claims);
            if session_claims.is_empty() && !window.recorded.contains(stem.as_str()) {
                continue;
            }
            let ClaudeFile {
                log: mut parsed,
                mut markers,
            } = ClaudeFile::clone(&main);
            // The subagents of a session are in its own folder, which is not followed if it is a link.
            let session_dir = slug.path().join(&stem);
            let subagent_dir = session_dir.join("subagents");
            let mut has_subagent_logs = false;
            if is_real_dir(&session_dir) && is_real_dir(&subagent_dir) {
                for sub in files_in(&subagent_dir) {
                    let sub_path = sub.path();
                    if sub_path.extension().is_none_or(|e| e != "jsonl") {
                        continue;
                    }
                    has_subagent_logs = true;
                    if pass.over_limit(&mut state) {
                        break;
                    }
                    let parse = |text: &str| ClaudeFile::subagent(text, &stem, &logs.ids);
                    if let Some(sub) =
                        pass.load(&sub_path, &stem, &mut logs.claude, parse, &mut state)
                    {
                        parsed.skipped.add(&sub.log.skipped);
                        // A subagent that ran a Jidoka command driving a run is that run's coordinator (a
                        // plan step agent), not a subagent of it; reading the run does not count. It still
                        // does not claim the session.
                        let own_run = window.names_any(&sub.log.drives);
                        for (key, mut response) in sub.log.responses.clone() {
                            response.subagent &= !own_run;
                            parsed
                                .responses
                                .entry(key)
                                // The main transcript may hold the line too, without its work.
                                .and_modify(|held| {
                                    held.work_start = held.work_start.min(response.work_start);
                                })
                                .or_insert(response);
                        }
                        markers.absorb(sub.markers.clone());
                    }
                }
            }
            if !plain_id(&stem) {
                continue;
            }
            skipped_notes(
                "Claude Code",
                &stem,
                &parsed.skipped,
                parsed.responses.is_empty(),
                &mut state.notes,
            );
            for (key, response) in parsed.responses {
                match seen.get_mut(&key) {
                    Some(existing) => {
                        merge_repeat(existing, &response);
                        existing.commands.extend(response.commands);
                        existing.other_tool |= response.other_tool;
                        existing.any_tool |= response.any_tool;
                        existing.tool_output_bytes =
                            existing.tool_output_bytes.max(response.tool_output_bytes);
                    }
                    None => {
                        seen.insert(key, response);
                    }
                }
            }
            let entry = claims.entry(stem.clone()).or_default();
            entry.0.extend(session_claims);
            entry.1 |= has_subagent_logs;
            kept.entry(stem).or_default().absorb(markers);
        }
    }
    let mut by_session: BTreeMap<String, Vec<Response>> = BTreeMap::new();
    for response in seen.into_values() {
        by_session
            .entry(response.session.clone())
            .or_default()
            .push(response);
    }
    for (id, (claims, has_subagent_logs)) in claims {
        let mut responses = by_session.remove(&id).unwrap_or_default();
        responses.sort_by_key(|response| response.ts);
        let mut markers = kept.remove(&id).unwrap_or_default();
        markers.pauses.sort_by_key(|(_, at)| *at);
        markers.activity.sort_unstable();
        markers.activity.dedup();
        markers.skills.sort();
        markers.skills.dedup();
        out.sessions.push(LogSession {
            id,
            has_subagent_logs,
            claims,
            responses,
            pauses: markers.pauses,
            activity: markers.activity,
            attention: markers.attention,
            skills: markers.skills,
        });
    }
    out.notes = state.notes;
    out.timed_out = state.timed_out;
    out.truncated = state.truncated;
    out
}
