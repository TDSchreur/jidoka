//! Readers for the session logs of Claude Code, Codex and Copilot, for Token usage and for the request
//! analysis alike. A response keeps only its model, reasoning effort (Claude Code and Codex record it), token
//! counts, timestamp and the shell commands of its tool calls, which the request analysis classifies and
//! drops; a session keeps the names and times of the skills the agent used and which run ids its executed
//! Jidoka commands name (the Session claim in the glossary). No conversation text, prompt, tool output or
//! credential leaves this module. Claude Code logs also give the moments of pause markers (usage limit,
//! compaction) and of activity, as timestamps only.
//!
//! Formats (see the README for what is validated): Claude Code transcripts and their subagent transcripts,
//! Codex rollout files, and Copilot `events.jsonl` files. Each Agent has one adapter, an [`AgentLogs`] in
//! [`READERS`], and both reports read through it.

mod claude;
mod codex;
mod copilot;

use crate::{
    agent::Agent,
    run::Run,
    timestamps,
    usage::{
        pauses::PauseKind,
        shell_commands::{
            MAX_COMMAND_BYTES, Shell, ShellCommand, Variables, named_runs, run_claims,
        },
        token_usage::Tokens,
    },
};
use ruzstd::decoding::StreamingDecoder;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsString,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Instant, UNIX_EPOCH},
};

/// The largest log read, measured decompressed.
///
/// Real session logs are a few megabytes, so a bigger one is skipped.
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// A day. Codex keeps its rollouts in one folder per day, and a run may start late in the previous one.
pub(crate) const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// The longest model name or session id kept from a log: real ones are far shorter, so a longer one is junk.
const MAX_NAME_LEN: usize = 100;
/// How long before a run started a log may still have been written for it: file times are coarse and clocks
/// differ.
pub(crate) const MTIME_SLACK_MS: u64 = 5 * 60 * 1000;
/// Limits on one pass over the logs, so a huge or hostile log folder cannot exhaust memory or time.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ReadLimits {
    pub(crate) files: usize,
    pub(crate) bytes: u64,
}

/// Real log folders hold a few thousand files of a few megabytes each, so these are far above any real one.
impl Default for ReadLimits {
    fn default() -> Self {
        Self {
            files: 20_000,
            bytes: 512 * 1024 * 1024,
        }
    }
}

/// The adapter that reads one Agent's session logs. Each Agent has exactly one, in [`READERS`]; adding an
/// Agent means adding its adapter there.
pub(crate) trait AgentLogs: Sync {
    /// The Agent whose logs this adapter reads.
    fn agent(&self) -> Agent;

    /// The log folder inside the Agent home, such as `projects` in `~/.claude`.
    fn log_folder(&self) -> &'static str;

    /// Reads the sessions under `root` that the window's runs claim.
    ///
    /// `root` is the Agent's log folder. A session is read when it executed a Jidoka command naming a run in
    /// the window or was recorded for one (the Session claim), within `deadline` and `limits`. A file that
    /// `logs` already holds is not read again, but counts for the limits all the same.
    fn read(
        &self,
        root: &Path,
        window: &RunWindow,
        logs: &mut ParsedLogs,
        deadline: Instant,
        limits: ReadLimits,
    ) -> LogRead;
}

/// The adapter of every Agent, in the order their logs are read and their notes listed.
pub(crate) const READERS: [&dyn AgentLogs; 3] = [
    &claude::ClaudeLogs,
    &codex::CodexLogs,
    &copilot::CopilotLogs,
];

/// Where each Agent keeps its session logs.
#[derive(Clone, Debug)]
pub(crate) struct Roots {
    folders: BTreeMap<&'static str, PathBuf>,
}

impl Roots {
    /// The log folder in each Agent home that `home_of` gives.
    pub(crate) fn from_homes(home_of: impl Fn(Agent) -> PathBuf) -> Self {
        let folders = READERS
            .iter()
            .map(|reader| {
                let agent = reader.agent();
                (agent.name(), home_of(agent).join(reader.log_folder()))
            })
            .collect();
        Self { folders }
    }

    /// The log folders in each Agent home under the user's `home`, as `Agent::home` finds them.
    pub(crate) fn from_home(home: &Path, var: &dyn Fn(&str) -> Option<OsString>) -> Self {
        Self::from_homes(|agent| agent.home(home, var))
    }

    /// The log folder of `agent`.
    ///
    /// # Panics
    ///
    /// When `agent` has no adapter in [`READERS`], which a test rules out.
    pub(crate) fn get(&self, agent: Agent) -> &Path {
        self.folders
            .get(agent.name())
            .unwrap_or_else(|| panic!("{} has no log reader", agent.name()))
    }

    /// These roots with the Agent homes `run` recorded in place of this environment's.
    ///
    /// A run is read from the home its agent ran in. A recorded home that is not absolute is ignored, and so
    /// is one of an unknown agent in an edited record (the server accepts only known agents).
    pub(crate) fn for_run(&self, run: &Run) -> Self {
        let mut roots = self.clone();
        for reader in READERS {
            let Some(home) = run.agent_homes.get(reader.agent().name()) else {
                continue;
            };
            let home = Path::new(home);
            if home.is_absolute() {
                roots
                    .folders
                    .insert(reader.agent().name(), home.join(reader.log_folder()));
            }
        }
        roots
    }
}

/// Something that limits what a session's usage covers.
#[derive(Debug)]
pub(crate) struct Note {
    /// The session it is about; `None` when it concerns the reading as a whole.
    pub(crate) session: Option<String>,
    pub(crate) text: String,
}

#[derive(Debug, Default)]
pub(crate) struct ReadResult {
    pub(crate) sessions: Vec<LogSession>,
    pub(crate) notes: Vec<Note>,
    /// How many of the three log folders exist.
    pub(crate) roots_found: usize,
    pub(crate) timed_out: bool,
    /// Reading stopped at a limit on the number or size of the logs.
    pub(crate) truncated: bool,
}

// --- shared pieces ----------------------------------------------------------------------------------

/// A model name that is safe to store and print: a log is written by another program.
pub(crate) fn model_name(value: &Value) -> Option<String> {
    let name = value.as_str()?;
    let mut chars = name.chars();
    let first = chars.next()?;
    (first.is_ascii_alphanumeric()
        && name.len() <= MAX_NAME_LEN
        && chars.all(|c| c.is_ascii_alphanumeric() || "._:/@+-".contains(c)))
    .then(|| name.to_string())
}

/// Longest effort text kept. The known efforts (`low`, `medium`, `high`, `xhigh`, `max`, `ultra`) are short.
const MAX_EFFORT_LEN: usize = 16;

/// A reasoning effort that is safe to store and print: a log is written by another program. Claude Code
/// writes it as `effort` (and `perTurnEffort`, the same value) on each response.
fn effort_name(value: &Value) -> Option<String> {
    let name = value.as_str()?;
    (!name.is_empty()
        && name.len() <= MAX_EFFORT_LEN
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
    .then(|| name.to_string())
}

/// A token count, or `None` when the log holds no usable one.
pub(crate) fn count(value: Option<&Value>) -> Option<u64> {
    value?.as_u64().filter(|n| *n < (1 << 53))
}

pub(crate) fn timestamp(value: Option<&Value>) -> Option<u64> {
    timestamps::parse(value?.as_str()?)
}

/// Whether a Codex `task_complete` payload says its turn ended at the account's usage limit.
pub(crate) fn codex_hit_usage_limit(payload: &Value) -> bool {
    payload["error"]["codex_error_info"] == "usage_limit_exceeded"
}

/// Whether a Copilot record is a `session.error` for a quota or rate limit.
pub(crate) fn copilot_hit_usage_limit(record: &Value) -> bool {
    record["type"] == "session.error"
        && matches!(
            record["data"]["errorType"].as_str(),
            Some("quota" | "rate_limit")
        )
}

pub(crate) fn modified_ms(path: &Path) -> Option<u64> {
    let modified = fs::symlink_metadata(path).ok()?.modified().ok()?;
    u64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

pub(crate) enum LogFile {
    Content(String),
    /// Not a regular file, so not followed.
    Skipped,
    TooBig,
}

/// The text of a regular log file, decompressed when its name ends in `.zst`.
///
/// A link or special file is not followed.
pub(crate) fn read_text(path: &Path) -> io::Result<LogFile> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() {
        return Ok(LogFile::Skipped);
    }
    if meta.len() > MAX_FILE_BYTES {
        return Ok(LogFile::TooBig);
    }
    let bytes = if path.extension().is_some_and(|extension| extension == "zst") {
        read_zstd(path)?
    } else {
        fs::read(path)?
    };
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Ok(LogFile::TooBig);
    }
    Ok(LogFile::Content(
        String::from_utf8_lossy(&bytes).into_owned(),
    ))
}

/// The content of a zstd log, decompressed in memory and cut off one byte past [`MAX_FILE_BYTES`].
///
/// # Errors
///
/// When the file cannot be read, or is not exactly one complete zstd frame.
fn read_zstd(path: &Path) -> io::Result<Vec<u8>> {
    let damaged = |error: &dyn std::fmt::Display| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the zstd data is damaged or incomplete: {error}"),
        )
    };
    // The decoder buffers a whole window before any output, so the window needs the same limit.
    let mut decoder =
        StreamingDecoder::new_with_max_window_size(fs::File::open(path)?, MAX_FILE_BYTES)
            .map_err(|error| damaged(&error))?;
    let mut bytes = Vec::new();
    (&mut decoder)
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| damaged(&error))?;
    // The decoder stops after one frame, so anything left would be silently missing from the log.
    if bytes.len() as u64 <= MAX_FILE_BYTES && decoder.get_mut().read(&mut [0])? != 0 {
        return Err(damaged(&"data follows the first frame"));
    }
    Ok(bytes)
}

fn sorted_dir(path: &Path) -> Vec<fs::DirEntry> {
    let mut entries: Vec<fs::DirEntry> = fs::read_dir(path)
        .map(|dir| dir.flatten().collect())
        .unwrap_or_default();
    entries.sort_by_key(fs::DirEntry::file_name);
    entries
}

/// The folders inside `path`. A link to a folder is not followed, so a link cannot lead out of the log folder.
pub(crate) fn sub_dirs(path: &Path) -> Vec<fs::DirEntry> {
    let mut entries = sorted_dir(path);
    entries.retain(|e| e.file_type().is_ok_and(|t| t.is_dir()));
    entries
}

/// The regular files inside `path`; links are not followed.
pub(crate) fn files_in(path: &Path) -> Vec<fs::DirEntry> {
    let mut entries = sorted_dir(path);
    entries.retain(|e| e.file_type().is_ok_and(|t| t.is_file()));
    entries
}

/// A response is often written more than once, sometimes with growing counts: the largest of each field wins.
pub(crate) fn merge_largest(into: &mut Tokens, other: &Tokens) {
    let max = |a: Option<u64>, b: Option<u64>| match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    into.input = max(into.input, other.input);
    into.cache_read = max(into.cache_read, other.cache_read);
    into.cache_write = max(into.cache_write, other.cache_write);
    into.cache_write_1h = max(into.cache_write_1h, other.cache_write_1h);
    into.output = max(into.output, other.output);
    into.reasoning = max(into.reasoning, other.reasoning);
}

/// Merges a repeat of a response into the one already held: the largest counts and the earliest work start.
pub(crate) fn merge_repeat(into: &mut Response, repeat: &Response) {
    merge_largest(&mut into.tokens, &repeat.tokens);
    into.work_start = into.work_start.min(repeat.work_start);
}

/// The pause markers, moments of activity, attention signals and skills one session's logs gave: all but the
/// responses, which an adapter reads on their own.
#[derive(Clone, Default)]
struct Markers {
    pauses: Vec<(PauseKind, u64)>,
    activity: Vec<u64>,
    attention: Vec<(u64, crate::usage::attention::Signal)>,
    skills: Vec<(u64, String)>,
}

impl Markers {
    fn absorb(&mut self, other: Markers) {
        self.pauses.extend(other.pauses);
        self.activity.extend(other.activity);
        self.attention.extend(other.attention);
        self.skills.extend(other.skills);
    }
}

/// The longest skill name kept: real ones are far shorter, so a longer one is junk.
const MAX_SKILL_NAME_LEN: usize = 64;

/// Whether `c` can be part of a skill name: letters, digits and `-_.:` (`:` joins a plugin and its skill).
fn is_skill_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-_.:".contains(c)
}

/// A skill name as the logs write it. Anything else is not a skill name, so no path or text slips into a report.
fn skill_name(raw: &str) -> Option<String> {
    let plain = raw.len() <= MAX_SKILL_NAME_LEN
        && raw.chars().all(is_skill_char)
        && raw.chars().any(|c| c.is_ascii_alphanumeric());
    plain.then(|| raw.to_string())
}

/// The programs that read a file to the agent. A command that only lists, searches or edits a skill's
/// file (`ls`, `rg`, `git diff`, `apply_patch`) does not load the skill, so it does not count.
const FILE_READERS: [&str; 9] = [
    "cat",
    "sed",
    "head",
    "tail",
    "less",
    "more",
    "bat",
    "nl",
    "Get-Content",
];

/// The names of the skills a shell command reads: each `<name>/SKILL.md` (or `<name>\SKILL.md`) in a
/// command that runs a file reader. That is how Codex loads a skill, as it has no tool for it. A command
/// that also lists or searches skill files is still counted when it reads one; the names it lists are
/// then counted too, which is a heuristic.
fn skills_read_by(command: &str) -> Vec<String> {
    let reads = command
        .split(|c: char| c.is_whitespace() || "\"'`;&|(){}".contains(c))
        .any(|word| FILE_READERS.contains(&word.rsplit('/').next().unwrap_or(word)));
    if !reads || command.contains("*** ") {
        return Vec::new();
    }
    command
        .match_indices("SKILL.md")
        .filter_map(|(end, _)| {
            // Arguments are JSON text, so a Windows separator may be doubled.
            let path = &command[..end];
            let before = path.trim_end_matches(['/', '\\']);
            if before.len() == path.len() {
                return None;
            }
            let start = before
                .rfind(|c: char| !is_skill_char(c))
                .map_or(0, |at| at + 1);
            skill_name(&before[start..])
        })
        .collect()
}

// --- what the adapters give ----------------------------------------------------------------------

/// One response of a session, reduced to what usage and the request analysis need.
#[derive(Clone, Debug)]
pub(crate) struct Response {
    pub(crate) session: String,
    /// Milliseconds since the Unix epoch.
    pub(crate) ts: u64,
    pub(crate) model: String,
    /// The reasoning effort the log recorded for the call, when it recorded one.
    pub(crate) effort: Option<String>,
    pub(crate) tokens: Tokens,
    /// Whether a subagent made the call.
    pub(crate) subagent: bool,
    /// The time of the first response of the piece of work this one belongs to, such as one subagent task.
    pub(crate) work_start: u64,
    /// The shell commands of its tool calls, for the request analysis to classify. Nothing else of a tool
    /// call is kept.
    pub(crate) commands: Vec<ShellCommand>,
    /// It called a tool that is not a shell.
    pub(crate) other_tool: bool,
    pub(crate) any_tool: bool,
    /// Whether the log says which tool calls it made. A Copilot usage record whose message is missing does not.
    pub(crate) calls_known: bool,
    /// The bytes of text its tool calls returned; unknown when the log does not say.
    pub(crate) tool_output_bytes: Option<u64>,
}

/// A session that executed a Jidoka command naming a run, or was recorded for one.
#[derive(Debug)]
pub(crate) struct LogSession {
    pub(crate) id: String,
    /// Whether the session has subagent logs. Without them its figures cover the coordinator only.
    pub(crate) has_subagent_logs: bool,
    /// The run ids an executed Jidoka command in this session names.
    pub(crate) claims: HashSet<String>,
    /// De-duplicated, sorted by time.
    pub(crate) responses: Vec<Response>,
    pub(crate) pauses: Vec<(PauseKind, u64)>,
    pub(crate) activity: Vec<u64>,
    pub(crate) attention: Vec<(u64, crate::usage::attention::Signal)>,
    pub(crate) skills: Vec<(u64, String)>,
}

impl LogSession {
    /// Whether the session belongs to `run`: it executed a Jidoka command that names the run, or the run
    /// recorded the session (the Session claim in the glossary).
    pub(crate) fn belongs_to(&self, run: &Run) -> bool {
        self.claims.contains(&run.id) || run.sessions.contains(&self.id)
    }
}

/// What one adapter read.
#[derive(Debug, Default)]
pub(crate) struct LogRead {
    pub(crate) sessions: Vec<LogSession>,
    pub(crate) notes: Vec<Note>,
    /// Whether the agent's log folder exists.
    pub(crate) root_found: bool,
    pub(crate) timed_out: bool,
    pub(crate) truncated: bool,
}

/// Whether two runs were active at the same time: then one of them starts a stretch of its active time while
/// the other is active.
pub(crate) fn overlaps(a: &Run, b: &Run) -> bool {
    a.active_starts().any(|start| b.active_at(start))
        || b.active_starts().any(|start| a.active_at(start))
}

/// The runs whose sessions one reading looks for, and since when: the target and the runs that overlap its
/// time, because only they can contest its sessions. Usage and the request analysis both read the logs
/// with the same window.
pub(crate) struct RunWindow<'a> {
    pub(crate) tracked: Vec<&'a Run>,
    pub(crate) ids: HashSet<&'a str>,
    /// The session ids the tracked runs recorded.
    pub(crate) recorded: HashSet<&'a str>,
    /// The earliest start of a tracked run, in milliseconds.
    pub(crate) from: u64,
}

impl<'a> RunWindow<'a> {
    /// `first` is the start of `target`'s timeline.
    pub(crate) fn new(target: &'a Run, runs: &'a [Run], first: u64) -> Self {
        let tracked: Vec<&Run> = runs
            .iter()
            .filter(|run| {
                run.id == target.id || (!run.timeline.is_empty() && overlaps(target, run))
            })
            .collect();
        let ids = tracked.iter().map(|run| run.id.as_str()).collect();
        let recorded = tracked
            .iter()
            .flat_map(|run| run.sessions.iter().map(String::as_str))
            .collect();
        let from = tracked
            .iter()
            .filter_map(|run| run.timeline.first())
            .map(|mark| mark.at)
            .min()
            .unwrap_or(first);
        Self {
            tracked,
            ids,
            recorded,
            from,
        }
    }

    /// The runs of the window among `named`, which may also name runs outside it.
    fn claims_in(&self, named: &HashSet<String>) -> HashSet<String> {
        named
            .iter()
            .filter(|id| self.ids.contains(id.as_str()))
            .cloned()
            .collect()
    }

    /// Whether `named` holds a run of the window.
    fn names_any(&self, named: &HashSet<String>) -> bool {
        named.iter().any(|id| self.ids.contains(id.as_str()))
    }
}

/// What an adapter skipped in one session's logs. Lines that looked like a response but could not be used
/// are counted, so the notes can say so instead of silently looking complete.
#[derive(Clone, Default)]
struct Skipped {
    /// Lines that were not valid JSON.
    malformed: usize,
    /// Valid lines that held no usable model, time or counts.
    unusable: usize,
    /// Responses that carry no id, so a repeat of them cannot be told from a new call.
    unidentified: usize,
}

impl Skipped {
    fn add(&mut self, other: &Skipped) {
        self.malformed += other.malformed;
        self.unusable += other.unusable;
        self.unidentified += other.unidentified;
    }
}

/// The notes about what was skipped in `session`'s logs, and about a session that held no response at all.
fn skipped_notes(
    agent: &str,
    session: &str,
    skipped: &Skipped,
    empty: bool,
    notes: &mut Vec<Note>,
) {
    let mut note = |text: String| {
        notes.push(Note {
            session: Some(session.to_string()),
            text,
        });
    };
    if skipped.malformed > 0 {
        note(format!(
            "{} malformed {agent} log line(s) were skipped",
            skipped.malformed
        ));
    }
    if skipped.unusable > 0 {
        note(format!(
            "{} {agent} usage line(s) had no usable model, time or count and were skipped",
            skipped.unusable
        ));
    }
    if skipped.unidentified > 0 {
        note(format!(
            "Could not check {agent} usage records without IDs for duplicates ({}). Repeated records may inflate totals.",
            skipped.unidentified
        ));
    }
    if empty {
        note(format!(
            "a {agent} session log held no usage entries in a recognised format"
        ));
    }
}

/// The bytes of text in a tool result, which is a string or a list of text blocks.
pub(crate) fn result_bytes(content: &Value) -> u64 {
    let bytes = match content {
        Value::String(text) => text.len(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| block["text"].as_str())
            .map(str::len)
            .sum(),
        _ => 0,
    };
    bytes as u64
}

/// Whether `path` is a folder itself, not a link to one.
pub(crate) fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

/// Whether a log's own file or folder name is safe to keep as a session id: a plain one.
fn plain_id(id: &str) -> bool {
    (1..=MAX_NAME_LEN).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

// --- reading ----------------------------------------------------------------------------------------

/// What reading one log file gave.
enum FileRead<T> {
    Parsed {
        /// The size of the text, which counts for [`ReadLimits`] each time the log is used.
        bytes: u64,
        log: Rc<T>,
    },
    /// Not a regular file, so not followed.
    Skipped,
    TooBig,
    /// The error that reading gave.
    Failed(String),
}

impl<T> FileRead<T> {
    fn of(path: &Path, parse: impl FnOnce(&str) -> T) -> Self {
        #[cfg(test)]
        tests::note_file_read(path);
        match read_text(path) {
            Ok(LogFile::Content(text)) => FileRead::Parsed {
                bytes: text.len() as u64,
                log: Rc::new(parse(&text)),
            },
            Ok(LogFile::Skipped) => FileRead::Skipped,
            Ok(LogFile::TooBig) => FileRead::TooBig,
            Err(error) => FileRead::Failed(error.to_string()),
        }
    }
}

/// The log files read so far, by path.
type Files<T> = HashMap<PathBuf, FileRead<T>>;

/// The parsed logs of one command, so that several runs can use a log that is read once.
///
/// A parsed log names every run of the command it claims or drives. Each reading narrows those to its own
/// [`RunWindow`], so a window may only hold runs these logs were made for.
pub(crate) struct ParsedLogs<'a> {
    ids: HashSet<&'a str>,
    /// The session ids the runs recorded.
    recorded: HashSet<&'a str>,
    /// Whether more than one run is read from these logs.
    shared: bool,
    claude: Files<claude::ClaudeFile>,
    /// `None` for a rollout without a usable `session_meta` line.
    codex: Files<Option<codex::Rollout>>,
    codex_details: Files<codex::RolloutDetails>,
    copilot: Files<copilot::CopilotFile>,
}

impl<'a> ParsedLogs<'a> {
    /// For one reading, of `window`.
    pub(crate) fn for_window(window: &RunWindow<'a>) -> Self {
        Self::new(window.tracked.iter().copied(), false)
    }

    /// For a reading of each of `runs`.
    pub(crate) fn shared_by(runs: &'a [Run]) -> Self {
        Self::new(runs.iter(), true)
    }

    fn new(runs: impl Iterator<Item = &'a Run>, shared: bool) -> Self {
        let (mut ids, mut recorded) = (HashSet::new(), HashSet::new());
        for run in runs {
            ids.insert(run.id.as_str());
            recorded.extend(run.sessions.iter().map(String::as_str));
        }
        Self {
            ids,
            recorded,
            shared,
            claude: Files::new(),
            codex: Files::new(),
            codex_details: Files::new(),
            copilot: Files::new(),
        }
    }
}

/// One pass over one agent's logs: what to look for and the limits, and how much has been read so far.
struct ReadPass<'a> {
    recorded: &'a HashSet<&'a str>,
    from: u64,
    deadline: Instant,
    limits: ReadLimits,
    files: usize,
    bytes: u64,
}

impl<'a> ReadPass<'a> {
    fn new(window: &'a RunWindow<'a>, deadline: Instant, limits: ReadLimits) -> Self {
        Self {
            recorded: &window.recorded,
            from: window.from,
            deadline,
            limits,
            files: 0,
            bytes: 0,
        }
    }

    /// Whether a log was last written well before the earliest run of interest, so it cannot hold its
    /// work. File times are coarse and clocks differ, so there is plenty of slack.
    fn stale(&self, path: &Path) -> bool {
        modified_ms(path).is_some_and(|m| m.saturating_add(MTIME_SLACK_MS) < self.from)
    }

    /// Whether to stop reading: out of time, or past the limit on the number or size of the logs.
    fn over_limit(&mut self, out: &mut ReadResult) -> bool {
        if Instant::now() > self.deadline {
            out.timed_out = true;
        }
        self.files += 1;
        if self.files > self.limits.files || self.bytes > self.limits.bytes {
            out.truncated = true;
        }
        out.timed_out || out.truncated
    }

    /// The parsed log at `path`, or a note about why not. It comes from `files` when it was read before.
    /// Only a session that was recorded for a run is named in a note, because only then is it known to matter.
    fn load<T>(
        &mut self,
        path: &Path,
        session: &str,
        files: &mut Files<T>,
        parse: impl FnOnce(&str) -> T,
        out: &mut ReadResult,
    ) -> Option<Rc<T>> {
        let recorded = self.recorded.contains(session);
        let mut note = |text: &str| {
            if recorded {
                out.notes.push(Note {
                    session: Some(session.to_string()),
                    text: text.to_string(),
                });
            }
        };
        let read = files
            .entry(path.to_path_buf())
            .or_insert_with(|| FileRead::of(path, parse));
        match read {
            FileRead::Parsed { bytes, log } => {
                self.bytes += *bytes;
                Some(Rc::clone(log))
            }
            FileRead::Skipped => None,
            FileRead::TooBig => {
                note("a session log larger than 64 MiB was not read");
                None
            }
            FileRead::Failed(error) => {
                note(&format!("a session log could not be read: {error}"));
                None
            }
        }
    }
}

/// Reads every session log that names a run in the window or was recorded for one, within `deadline`.
/// Files that `logs` already holds are not read again.
pub(crate) fn read_sessions(
    roots: &Roots,
    window: &RunWindow,
    logs: &mut ParsedLogs,
    deadline: Instant,
    limits: ReadLimits,
) -> ReadResult {
    let mut out = ReadResult::default();
    for reader in READERS {
        let read = reader.read(roots.get(reader.agent()), window, logs, deadline, limits);
        out.roots_found += usize::from(read.root_found);
        out.timed_out |= read.timed_out;
        out.truncated |= read.truncated;
        out.notes.extend(read.notes);
        out.sessions.extend(read.sessions);
    }
    out.sessions.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

#[cfg(test)]
mod tests;
