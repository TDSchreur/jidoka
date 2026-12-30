//! `jidoka run requests`: the model requests of a run per category, with their tokens.

use crate::{
    run::Run,
    run::inspect::shown,
    usage::{
        agent_logs::{Note, ReadLimits, Roots},
        request_logs::{Category, Request, request_of},
        session_attribution::{self, Attributed, LeadIn, Missing, SessionScan},
        stats::{number, table_with},
        token_usage::Tokens,
    },
};
use serde::Serialize;
use std::{collections::BTreeMap, time::Instant};

/// Requests and tokens of one category.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Counts {
    pub(crate) requests: u64,
    /// The bytes of text the tool calls of these requests returned, and the most one request got.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) tool_output_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) largest_tool_output_bytes: Option<u64>,
    #[serde(flatten)]
    pub(crate) tokens: Tokens,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct CategoryRow {
    pub(crate) category: Category,
    /// Whether these are the requests of subagents, shown apart from the coordinator's.
    pub(crate) subagent: bool,
    #[serde(flatten)]
    pub(crate) counts: Counts,
}

/// The requests of one run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RunRequests {
    pub(crate) run: String,
    pub(crate) title: String,
    pub(crate) categories: Vec<CategoryRow>,
    pub(crate) total: Counts,
    /// Requests that another run working at the same time could also claim; in neither run.
    pub(crate) ambiguous: Counts,
    /// Of the total, the requests of subagents.
    pub(crate) subagents: Counts,
    /// Sessions of the run with no subagent logs: their figures cover the coordinator only.
    pub(crate) coordinator_only_sessions: Vec<String>,
    /// Requests whose commands also updated the run, next to other work. They are counted in their own
    /// category; this is a count beside the categories, not one of them.
    pub(crate) chained_reporting: u64,
    /// Requests whose commands fit more than one category.
    pub(crate) several_categories: u64,
    pub(crate) sessions: Vec<String>,
    pub(crate) notes: Vec<String>,
    /// Why no session of the run was found, for pooling; the notes say it to the user.
    #[serde(skip)]
    pub(crate) missing: Option<Missing>,
}

impl Counts {
    /// Adds `other` into these counts. A tool output size known on one side only stays known.
    pub(crate) fn merge(&mut self, other: &Counts) {
        self.requests += other.requests;
        self.tokens.add(&other.tokens);
        if let Some(bytes) = other.tool_output_bytes {
            self.tool_output_bytes =
                Some(self.tool_output_bytes.unwrap_or(0).saturating_add(bytes));
        }
        if let Some(bytes) = other.largest_tool_output_bytes {
            self.largest_tool_output_bytes =
                Some(self.largest_tool_output_bytes.unwrap_or(0).max(bytes));
        }
    }
}

fn add(counts: &mut Counts, request: &Request) {
    counts.requests += 1;
    counts.tokens.add(&request.tokens);
    if let Some(bytes) = request.tool_output_bytes {
        counts.tool_output_bytes =
            Some(counts.tool_output_bytes.unwrap_or(0).saturating_add(bytes));
        counts.largest_tool_output_bytes =
            Some(counts.largest_tool_output_bytes.unwrap_or(0).max(bytes));
    }
}

/// How long before a run's first mark the request that starts it may be. The model writes that request
/// before `jidoka run start` executes and creates the run, so it always falls just before the first mark.
const START_GRACE_MS: u64 = 120_000;

/// The lead-in of the request analysis: workspace work up to `START_GRACE_MS` before the first mark.
const WORKSPACE_LEAD_IN: LeadIn = LeadIn {
    ms: START_GRACE_MS,
    applies: |response| request_of(response).category == Category::Workspace,
};

/// The texts of the reading's `notes` that are about this run, each once.
///
/// A note about another run's session is not this run's: a run that claims sessions keeps the scan-wide
/// notes and those of the claimed ones; a run that claims none keeps those of its `recorded` sessions.
fn run_notes(notes: &[Note], claimed: &[&str], recorded: &[String]) -> Vec<String> {
    let mut texts = Vec::new();
    for note in notes {
        let wanted = match &note.session {
            Some(id) if claimed.is_empty() => recorded.contains(id),
            Some(id) => claimed.contains(&id.as_str()),
            None => !claimed.is_empty(),
        };
        if wanted && !texts.contains(&note.text) {
            texts.push(note.text.clone());
        }
    }
    texts
}

/// The requests of `target` from the agents' session logs. `runs` holds every run, so a request that two
/// runs working at the same time could both claim is in neither. Never fails: whatever cannot be read
/// becomes a note.
pub(crate) fn analyze(
    target: &Run,
    runs: &[Run],
    roots: &Roots,
    now: u64,
    deadline: Instant,
    limits: ReadLimits,
) -> RunRequests {
    let scan = session_attribution::scan(target, runs, roots, None, deadline, limits);
    analyze_scan(target, scan, now)
}

/// The requests of `target` in what `scan` read for it, or the note on why it cannot be scanned.
pub(crate) fn analyze_scan(
    target: &Run,
    scan: Result<SessionScan, &'static str>,
    now: u64,
) -> RunRequests {
    let mut result = RunRequests {
        run: target.id.clone(),
        title: target.title.clone(),
        categories: Vec::new(),
        total: Counts::default(),
        ambiguous: Counts::default(),
        subagents: Counts::default(),
        coordinator_only_sessions: Vec::new(),
        chained_reporting: 0,
        several_categories: 0,
        sessions: Vec::new(),
        notes: Vec::new(),
        missing: None,
    };
    let scan = match scan {
        Ok(scan) => scan,
        Err(reason) => {
            result.notes.push(reason.to_string());
            return result;
        }
    };
    let read = &scan.read;
    let claimed: Vec<&str> = scan.claimed().iter().map(|s| s.id.as_str()).collect();
    result.notes = run_notes(&read.notes, &claimed, &target.sessions);
    if read.timed_out {
        result
            .notes
            .push("reading the session logs took too long; the counts may be incomplete".into());
    }
    if read.truncated {
        result.notes.push(
            "reading the session logs stopped at its limit on their number and size; the counts may be incomplete"
                .into(),
        );
    }
    if let Some(missing) = scan.missing() {
        let note = match &missing {
            // The note on the cut-short reading above already says it.
            Missing::CutShort(_) => None,
            Missing::RecordedNotFound(note) => Some(note.clone()),
            Missing::NoLogs => Some(session_attribution::NO_LOGS.to_string()),
            Missing::Unclaimed => Some(
                "no session log executed a jidoka run update for this run and none was recorded for it"
                    .to_string(),
            ),
        };
        result.notes.extend(note);
        result.missing = Some(missing);
        return result;
    }
    let attribution = scan.attribute(now, Some(WORKSPACE_LEAD_IN));
    for response in &attribution.ambiguous {
        add(&mut result.ambiguous, &request_of(response));
    }
    let mut by_category: BTreeMap<(Category, bool), Counts> = BTreeMap::new();
    for Attributed { response, .. } in &attribution.responses {
        let request = &request_of(response);
        add(
            by_category
                .entry((request.category, request.subagent))
                .or_default(),
            request,
        );
        add(&mut result.total, request);
        if request.subagent {
            add(&mut result.subagents, request);
        }
        result.chained_reporting += u64::from(request.chained_reporting);
        result.several_categories += u64::from(request.several_categories);
    }
    for session in &attribution.sessions {
        result.sessions.push(session.id.clone());
        if !session.has_subagent_logs {
            result.coordinator_only_sessions.push(session.id.clone());
        }
    }
    result.categories = by_category
        .into_iter()
        .map(|((category, subagent), counts)| CategoryRow {
            category,
            subagent,
            counts,
        })
        .collect();
    push_summary_notes(&mut result);
    result
}

/// The notes that explain the totals: subagents, coordinator-only sessions, uncategorized and ambiguous
/// requests, and an empty result.
fn push_summary_notes(result: &mut RunRequests) {
    if result.subagents.requests > 0 {
        result.notes.push(format!(
            "Subagent requests are included: {} of the {} requests",
            result.subagents.requests, result.total.requests
        ));
    }
    if !result.coordinator_only_sessions.is_empty() {
        result.notes.push(format!(
            "{} of {} sessions have no subagent logs, so their figures are coordinator-only",
            result.coordinator_only_sessions.len(),
            result.sessions.len()
        ));
    }
    if result
        .categories
        .iter()
        .any(|row| row.category == Category::NotCategorized)
    {
        result.notes.push(
            "Some Copilot requests have no matching assistant message in the log, so they are not categorized and have no tool output size; the tool output totals leave them out".into(),
        );
    }
    if result.ambiguous.requests > 0 {
        result.notes.push(format!(
            "{} requests were made in a session shared with another run at the same time and are in neither run",
            result.ambiguous.requests
        ));
    }
    if result.total.requests == 0 {
        result
            .notes
            .push("the matched session logs hold no requests inside the run's time".into());
    }
}

fn share(part: u64, whole: u64) -> String {
    if whole == 0 {
        return "-".into();
    }
    format!("{:.1}%", part as f64 * 100.0 / whole as f64)
}

pub(crate) fn cells(label: &str, counts: &Counts, total: u64) -> Vec<String> {
    vec![
        label.to_string(),
        number(Some(counts.requests)),
        share(counts.requests, total),
        number(counts.tokens.input),
        number(counts.tokens.cache_read),
        number(counts.tokens.cache_write),
        number(counts.tokens.output),
        number(counts.tool_output_bytes),
        number(counts.largest_tool_output_bytes),
    ]
}

fn plural(count: u64) -> &'static str {
    if count == 1 { "request" } else { "requests" }
}

const EXPLANATION: &str = "A model request is one response of the model, counted once. Each has one category from its shell commands. Tokens are separate columns; n/a means the log did not report it, and it is never zero. Tool output is the bytes of text the tool calls returned.";

pub(crate) fn render_run(result: &RunRequests) -> String {
    let mut out = format!(
        "Model requests of run {}: {}\n\n{EXPLANATION}\n\n",
        shown(&result.run),
        shown(&result.title)
    );
    let total = result.total.requests;
    let mut rows: Vec<Vec<String>> = result
        .categories
        .iter()
        .map(|row| {
            let label = if row.subagent {
                format!("{} (subagents)", row.category.label())
            } else {
                row.category.label().to_string()
            };
            cells(&label, &row.counts, total)
        })
        .collect();
    if total > 0 {
        rows.push(cells("total", &result.total, total));
        if result.subagents.requests > 0 {
            rows.push(cells("of which subagents", &result.subagents, total));
        }
        out.push_str(&table_with(
            &rows,
            &[
                "Category",
                "Requests",
                "Share",
                "Input",
                "Cache read",
                "Cache write",
                "Output",
                "Tool output",
                "Largest",
            ],
            1,
        ));
    } else {
        out.push_str("  No requests were counted.\n");
    }
    if total > 0 {
        out.push_str(&format!(
            "\nChained reporting: {} {} (counted in their own categories)\nRequests that fit more than one category: {} {} (each counted in the first)\n",
            result.chained_reporting,
            plural(result.chained_reporting),
            result.several_categories,
            plural(result.several_categories),
        ));
    }
    if result.ambiguous.requests > 0 {
        out.push_str(&format!(
            "\nNot assigned to either run: {} requests\n",
            number(Some(result.ambiguous.requests))
        ));
    }
    if !result.notes.is_empty() {
        out.push_str("\nWhat these figures do not cover\n");
        for note in &result.notes {
            out.push_str(&format!("  - {}\n", shown(note)));
        }
    }
    out
}

/// How long the request analysis of one run may read logs.
const RUN_REQUESTS_DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);

/// `jidoka run requests <id> [--json]`: the model requests of one run.
pub(crate) struct RequestsCommand;

impl crate::cli::Command for RequestsCommand {
    /// The run id, and whether to print JSON.
    type Options = (String, bool);
    type Outcome = RunRequests;

    fn parse(words: &[&str]) -> Result<Self::Options, Box<dyn std::error::Error>> {
        let (id, options) = crate::cli::split_first(words);
        let json = crate::cli::parse_json_flag(options)?;
        Ok((id.to_owned(), json))
    }

    fn run((id, _): &Self::Options) -> Result<RunRequests, Box<dyn std::error::Error>> {
        let target = crate::client::get_run(id)?;
        let runs = crate::client::fetch_runs(&crate::client::address()?)?;
        let roots = Roots::from_home(&crate::install::home_dir()?, &|name| std::env::var_os(name));
        Ok(analyze(
            &target,
            &runs,
            &roots,
            crate::run::updated_now()?,
            Instant::now() + RUN_REQUESTS_DEADLINE,
            ReadLimits::default(),
        ))
    }

    fn render(
        &(_, json): &Self::Options,
        result: RunRequests,
    ) -> Result<crate::cli::Output, Box<dyn std::error::Error>> {
        Ok(crate::cli::Output::json_or_text(json, &result, || {
            render_run(&result)
        })?)
    }
}

#[cfg(test)]
#[path = "requests_tests.rs"]
mod tests;
