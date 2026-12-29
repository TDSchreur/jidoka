//! The readable form of a run, for `jidoka run inspect`: everything a new session needs to continue it.

use crate::routing::{ModelChoice, ModelRouting, model_matches};
use crate::run::{
    AgentLiveness, Completion, MAX_EVENTS, Mode, Run, RunEventKind, RunStatus, Stage, TicketStatus,
};
use crate::{
    timestamps,
    usage::{
        stats::number,
        token_usage::{Tokens, Usage, UsageStatus, coordinator_fresh, has_judged_subagents},
    },
};
use std::collections::BTreeSet;

const UNKNOWN: &str = "unknown (not recorded)";

pub(crate) fn status_name(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Running => "running",
        RunStatus::Blocked => "blocked",
        RunStatus::Done => "done",
    }
}

fn ticket_mark(status: TicketStatus) -> &'static str {
    match status {
        TicketStatus::Pending => "pending    ",
        TicketStatus::InProgress => "in-progress",
        TicketStatus::Done => "done       ",
    }
}

/// Text from the record is shown on one line with control and direction-changing characters replaced,
/// so it can neither rewrite the terminal nor pass for another line of the report.
pub(crate) fn shown(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' => ' ',
            '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}' => '\u{FFFD}',
            c if c.is_control() => '\u{FFFD}',
            c => c,
        })
        .collect()
}

fn field(label: &str, value: Option<&str>) -> String {
    format!(
        "{label:<14}{}\n",
        value.map_or_else(|| UNKNOWN.to_string(), shown)
    )
}

/// The model each Stage is routed to; a Stage the selection does not map is not routed.
fn routing_section(
    routing: &ModelRouting,
    usage: Option<&Usage>,
    rework: Option<u32>,
    ci_failed: usize,
) -> String {
    let effective_build = routing.effective(Stage::Build, rework);
    let mut out = format!("Model routing {}\n", routing.agent.name());
    for stage in Stage::ALL {
        let choice = routing.choice_for(stage);
        let line = match choice {
            Some(choice) => {
                let overridden = if routing.overrides.contains_key(&stage) {
                    " (override)"
                } else {
                    ""
                };
                format!("{}{overridden}", choice_text(choice))
            }
            None => "not routed".to_string(),
        };
        out.push_str(&format!("  {:<6}  {line}\n", stage.name()));
        if let Some(complex) = routing.complex.get(&stage) {
            out.push_str(&format!(
                "          complex option {}\n",
                choice_text(complex)
            ));
        }
        if stage == Stage::Finish
            && let Some(build) = effective_build.as_ref()
        {
            out.push_str(&format!(
                "          CI repair uses Build: {}\n",
                choice_text(build)
            ));
        }
        let ci = (stage == Stage::Finish)
            .then_some(effective_build.as_ref())
            .flatten();
        let requested = displayed_choice(routing, stage, rework);
        let prior = routing
            .prior_choices
            .get(&stage)
            .filter(|choices| !choices.is_empty());
        if requested.is_some() || prior.is_some() {
            let (observed, _) =
                observed_text(requested.as_ref(), stage, usage, routing, rework, ci_failed);
            out.push_str(&format!("          observed: {observed}\n"));
        }
        if let Some(prior) = prior {
            let choices: Vec<String> = prior.iter().map(choice_text).collect();
            out.push_str(&format!(
                "          prior assignments: {}\n",
                choices.join("; ")
            ));
        }
        if stage == Stage::Finish && ci.is_some() {
            out.push_str("          Finish usage aggregates PR text and CI repairs; task attribution is unavailable.\n");
        }
    }
    out
}

/// The route shown for `stage`: Finish without a route of its own shows the Build route that repairs CI.
fn displayed_choice(
    routing: &ModelRouting,
    stage: Stage,
    rework: Option<u32>,
) -> Option<ModelChoice> {
    routing.effective(stage, rework).or_else(|| {
        (stage == Stage::Finish)
            .then(|| routing.effective(Stage::Build, rework))
            .flatten()
    })
}

/// One routed stage for the dashboard: what was requested next to what the usage shows.
#[derive(Debug, serde::Serialize)]
pub(crate) struct RouteEntry {
    pub stage: Stage,
    pub model: String,
    pub effort: Option<String>,
    /// The ordered alternatives after `model`, empty for a single choice.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallbacks: Vec<ModelChoice>,
    #[serde(rename = "override")]
    pub overridden: bool,
    /// The same text `jidoka run inspect` prints after `observed: `.
    pub observed: String,
    /// True exactly when `observed` holds a `MISMATCH:` verdict.
    pub mismatch: bool,
}

/// The routed stages in order; a stage the selection does not map is left out.
pub(crate) fn route_entries(
    routing: &ModelRouting,
    usage: Option<&Usage>,
    rework: Option<u32>,
    ci_failed: usize,
) -> Vec<RouteEntry> {
    Stage::ALL
        .into_iter()
        .filter_map(|stage| {
            let choice = displayed_choice(routing, stage, rework)?;
            let (observed, mismatch) =
                observed_text(Some(&choice), stage, usage, routing, rework, ci_failed);
            Some(RouteEntry {
                stage,
                model: choice.model.clone(),
                effort: choice.effort.clone(),
                fallbacks: choice.fallbacks.clone(),
                overridden: routing.overrides.contains_key(&stage),
                observed,
                mismatch,
            })
        })
        .collect()
}

/// How often `pr wait` or the CI gate saw CI fail on the run.
pub(crate) fn ci_failures(run: &Run) -> usize {
    run.ci_outcomes
        .iter()
        .filter(|seen| {
            seen.stage == Stage::Finish && seen.outcome == crate::pr::wait::Outcome::Failed
        })
        .count()
}

/// What the run's usage shows for one model in one stage.
struct Seen<'a> {
    model: &'a str,
    efforts: BTreeSet<&'a str>,
    subagents: bool,
    /// All fresh tokens of the model in the stage, and the part subagents used.
    total: Tokens,
    subagent_tokens: Tokens,
    /// The part of `subagent_tokens` from work that began in another stage.
    carried_over: Tokens,
}

impl Seen<'_> {
    /// Whether the coordinator used the model: it did unless subagents account for every fresh token.
    fn coordinator(&self) -> bool {
        coordinator_fresh(&self.total, &self.subagent_tokens) != Some(0)
    }

    /// Whether a subagent used the model for work of this stage, which the request is judged by.
    fn judged(&self) -> bool {
        has_judged_subagents(&self.subagent_tokens, &self.carried_over)
    }
}

/// `(effort high, 505,029 fresh)` for one role of one model; an unreported count stays `n/a`.
fn role_text(s: &Seen, fresh: Option<u64>) -> String {
    let mut notes = Vec::new();
    if !s.efforts.is_empty() {
        notes.push(format!(
            "effort {}",
            join_efforts(s.efforts.iter().copied())
        ));
    }
    notes.push(match fresh {
        Some(_) => format!("{} fresh", number(fresh)),
        None => "fresh n/a".into(),
    });
    format!("{} ({})", shown(s.model), notes.join(", "))
}

/// The models the run's usage shows for `stage`, next to whether the request is met. The request is an
/// alias or an id and the log has an id, so both are shown and only a missing request counts. When an
/// effort was requested, it is compared with the efforts the logs recorded for the models that match.
fn observed_text(
    requested: Option<&ModelChoice>,
    stage: Stage,
    usage: Option<&Usage>,
    routing: &ModelRouting,
    rework: Option<u32>,
    ci_failed: usize,
) -> (String, bool) {
    let Some(usage) = usage else {
        return (
            "not tracked: usage has not been collected for this run yet".into(),
            false,
        );
    };
    if usage.status == UsageStatus::NotTracked {
        let reason = usage.reason.as_deref().unwrap_or("no reason recorded");
        return (format!("not tracked: {}", shown(reason)), false);
    }
    // Models in the order they first appear.
    let mut seen: Vec<Seen> = Vec::new();
    for row in usage
        .rows
        .iter()
        .filter(|row| row.stage == stage && routing.counts_model_usage(&row.model))
    {
        let subagents = !row.subagents.is_empty();
        let efforts = row.efforts.iter().map(String::as_str);
        match seen.iter_mut().find(|s| s.model == row.model) {
            Some(known) => {
                known.subagents |= subagents;
                known.efforts.extend(efforts);
                known.total.add(&row.tokens);
                known.subagent_tokens.add(&row.subagents);
                known.carried_over.add(&row.carried_over);
            }
            None => seen.push(Seen {
                model: &row.model,
                efforts: efforts.collect(),
                subagents,
                total: row.tokens,
                subagent_tokens: row.subagents,
                carried_over: row.carried_over,
            }),
        }
    }
    let partial = usage.status == UsageStatus::Partial;
    if seen.is_empty() {
        let why = match (usage.no_data.contains(&stage), partial) {
            (true, false) => " (no session log has entries for it)",
            (true, true) => " (no session log has entries for it; usage is partial)",
            (false, true) => " (usage is partial)",
            (false, false) => "",
        };
        return (format!("none recorded for this stage{why}"), false);
    }
    let coordinator: Vec<String> = seen
        .iter()
        .filter(|s| s.coordinator())
        .map(|s| role_text(s, coordinator_fresh(&s.total, &s.subagent_tokens)))
        .collect();
    let subagents: Vec<String> = seen
        .iter()
        .filter(|s| s.subagents)
        .map(|s| role_text(s, s.subagent_tokens.fresh()))
        .collect();
    let mut roles = Vec::new();
    if !coordinator.is_empty() {
        roles.push(format!("coordinator: {}", coordinator.join(", ")));
    }
    if !subagents.is_empty() {
        roles.push(format!("subagents: {}", subagents.join(", ")));
    }
    let list = roles.join("; ");
    let (verdict, mismatch) = if let Some(requested) = requested {
        if (stage == Stage::Finish && routing.choice_for(Stage::Build).is_some())
            || routing
                .prior_choices
                .get(&stage)
                .is_some_and(|choices| !choices.is_empty())
            || (stage == Stage::Build && rework.is_some())
        {
            aggregate_verdict(routing, stage, &seen, partial)
        } else {
            verdict(requested, &seen, partial)
        }
    } else {
        (
            "no current route; aggregate usage cannot establish prior compliance".into(),
            false,
        )
    };
    let by_design = if stage == Stage::Finish && !coordinator.is_empty() {
        "; coordinator usage at Finish is expected (opening the pull request, watching and syncing CI, summaries)"
    } else {
        ""
    };
    let repairs = repairs_note(routing, stage, rework, ci_failed, &seen, partial);
    let carried = carried_over_note(&seen);
    (
        format!("{list}; {verdict}{by_design}{repairs}{carried}"),
        mismatch,
    )
}

/// Names the models whose subagent usage in this stage all belongs to work of an earlier stage.
fn carried_over_note(seen: &[Seen]) -> String {
    let models: Vec<String> = seen
        .iter()
        .filter(|s| s.subagents && !s.judged())
        .map(|s| shown(s.model))
        .collect();
    if models.is_empty() {
        String::new()
    } else {
        format!(
            "; subagent usage of {} was carried over from an earlier stage",
            models.join(", ")
        )
    }
}

/// What failed CI says about the repairs at Finish: they were not seen on the CI repair route.
fn repairs_note(
    routing: &ModelRouting,
    stage: Stage,
    rework: Option<u32>,
    ci_failed: usize,
    seen: &[Seen],
    partial: bool,
) -> String {
    routing
        .effective(Stage::Build, rework)
        .filter(|repair| {
            stage == Stage::Finish
                && ci_failed > 0
                && !seen.iter().any(|s| {
                    s.judged()
                        && repair
                            .entries()
                            .any(|entry| model_matches(&entry.model, s.model))
                })
        })
        .map_or_else(String::new, |repair| {
            // Partial usage may lack the repairing subagent, so it cannot say who repaired.
            let who = if partial {
                " (usage is partial)"
            } else {
                ", so repairs stayed on the coordinator"
            };
            format!(
                "; CI failed {ci_failed}×; the CI repair route ({}) was not seen in a subagent{who}",
                choice_text(&repair)
            )
        })
}

/// Aggregate usage cannot establish which assignment or effort each subagent used.
fn aggregate_verdict(
    routing: &ModelRouting,
    stage: Stage,
    seen: &[Seen],
    partial: bool,
) -> (String, bool) {
    if !seen.iter().any(Seen::judged) {
        return if partial {
            ("kept on the coordinator (usage is partial)".into(), false)
        } else {
            ("kept on the coordinator".into(), false)
        };
    }
    let unexpected: Vec<&str> = seen
        .iter()
        .filter(|s| s.judged() && !routing.allows_model(stage, s.model))
        .map(|s| s.model)
        .collect();
    if unexpected.is_empty() {
        if partial {
            ("allowed models observed (usage is partial)".into(), false)
        } else {
            (
                "allowed models observed; assignment and effort attribution unavailable".into(),
                false,
            )
        }
    } else {
        unrelated_models_verdict(&unexpected, partial)
    }
}

/// The verdict for subagents on models the request does not list; partial usage cannot prove a mismatch.
fn unrelated_models_verdict(unexpected: &[&str], partial: bool) -> (String, bool) {
    let models = unexpected
        .iter()
        .map(|model| shown(model))
        .collect::<Vec<_>>()
        .join(", ");
    if partial {
        (
            format!("unrelated model {models} observed (usage is partial)"),
            false,
        )
    } else {
        (
            format!("MISMATCH: unrelated subagent model {models} observed"),
            true,
        )
    }
}

/// Whether the request is met by what was observed. Only subagents are routed, so their models are judged;
/// a stage with only coordinator usage is neutral.
fn verdict(requested: &ModelChoice, seen: &[Seen], partial: bool) -> (String, bool) {
    let model = requested
        .entries()
        .map(|entry| shown(&entry.model))
        .collect::<Vec<_>>()
        .join(" or ");
    if !seen.iter().any(Seen::judged) {
        let note = if partial { "; usage is partial" } else { "" };
        // A model that only carried-over subagents used is not the coordinator's.
        let text = if seen.iter().any(|s| {
            (!s.subagents || s.coordinator())
                && requested
                    .entries()
                    .any(|entry| model_matches(&entry.model, s.model))
        }) {
            format!("matches the request (kept on the coordinator{note})")
        } else if partial {
            "kept on the coordinator (usage is partial)".to_string()
        } else {
            "kept on the coordinator".to_string()
        };
        return (text, false);
    }
    let all_entries: Vec<_> = requested.entries().collect();
    // The first listed entry that a subagent ran on is the one the effort is compared with.
    let (requested, matching) = requested
        .entries()
        .find_map(|entry| {
            let matching: Vec<&Seen> = seen
                .iter()
                .filter(|s| s.judged() && model_matches(&entry.model, s.model))
                .collect();
            (!matching.is_empty()).then_some((entry, matching))
        })
        .unzip();
    let (Some(requested), Some(matching)) = (requested, matching) else {
        return if partial {
            (
                format!("{model} not observed (usage is partial, so it may be missing)"),
                false,
            )
        } else {
            (
                format!("MISMATCH: {model} was requested and never observed"),
                true,
            )
        };
    };
    let unexpected: Vec<&str> = seen
        .iter()
        .filter(|s| {
            s.judged()
                && !all_entries
                    .iter()
                    .any(|entry| model_matches(&entry.model, s.model))
        })
        .map(|s| s.model)
        .collect();
    if !unexpected.is_empty() {
        return unrelated_models_verdict(&unexpected, partial);
    }
    let mut notes = Vec::new();
    if let Some(want) = &requested.effort {
        let efforts: BTreeSet<&str> = matching
            .iter()
            .flat_map(|s| s.efforts.iter().copied())
            .collect();
        if efforts.is_empty() {
            notes.push("effort not recorded");
        } else if !efforts.iter().any(|e| e.eq_ignore_ascii_case(want)) {
            let (want, got) = (shown(want), join_efforts(efforts.iter().copied()));
            return if partial {
                (
                    format!(
                        "effort {want} not observed, only {got} (usage is partial, so it may be missing)"
                    ),
                    false,
                )
            } else {
                (
                    format!("MISMATCH: effort {want} was requested, observed {got}"),
                    true,
                )
            };
        }
    }
    if partial {
        notes.push("usage is partial");
    }
    let text = if notes.is_empty() {
        "matches the request".to_string()
    } else {
        format!("matches the request ({})", notes.join("; "))
    };
    (text, false)
}

/// A choice as one piece of text, such as `gpt-6, effort medium`; an ordered list shows its entries in order
/// joined by ` > `.
pub(crate) fn choice_text(choice: &ModelChoice) -> String {
    choice
        .entries()
        .map(|entry| {
            format!(
                "{}{}",
                shown(&entry.model),
                entry
                    .effort
                    .as_deref()
                    .map_or(String::new(), |e| format!(", effort {}", shown(e)))
            )
        })
        .collect::<Vec<_>>()
        .join(" > ")
}

/// Efforts as one piece of text, such as `high/medium`.
fn join_efforts<'a>(efforts: impl IntoIterator<Item = &'a str>) -> String {
    efforts.into_iter().map(shown).collect::<Vec<_>>().join("/")
}

/// The change group a run is in, shown only for a grouped run.
pub(crate) fn group_line(group: &str) -> String {
    field("Group", Some(group))
}

/// Where this run's plan is saved, as the last line of the report.
pub(crate) fn plan_line(plan: &str) -> String {
    field("Plan", Some(plan))
}

fn render_tickets(run: &Run, out: &mut String) {
    let done = run
        .tickets
        .iter()
        .filter(|t| t.status == TicketStatus::Done)
        .count();
    if run.tickets.is_empty() {
        out.push_str(if run.unticketed_attempt.is_some() {
            "Tickets       unticketed work\n"
        } else {
            "Tickets       none recorded\n"
        });
    } else {
        out.push_str(&format!(
            "Tickets       {done} of {} done\n",
            run.tickets.len()
        ));
        for ticket in &run.tickets {
            out.push_str(&format!(
                "  [{}] {} {}\n",
                ticket_mark(ticket.status),
                shown(&ticket.reference),
                shown(&ticket.title)
            ));
            if let Some(result) = crate::run::gate::latest_ticket_verification(run, ticket) {
                if let Some(commit) = &result.commit {
                    out.push_str(&format!("    Verification recorded at {}\n", shown(commit)));
                } else if !result.passed {
                    out.push_str("    Verification failed\n");
                }
            }
        }
    }
}

/// Blocked and resumed events, with a note when the oldest were dropped at the cap.
fn render_events(run: &Run, out: &mut String) {
    if run.events.is_empty() {
        return;
    }
    out.push_str("Events\n");
    if run.events.len() == MAX_EVENTS {
        out.push_str(&format!(
            "  (oldest events dropped; the newest {MAX_EVENTS} are kept)\n"
        ));
    }
    for event in &run.events {
        let kind = match event.kind {
            RunEventKind::Blocked => "blocked",
            RunEventKind::Resumed => "resumed",
        };
        let reason = event
            .reason
            .as_deref()
            .map_or_else(String::new, |reason| format!(": {}", shown(reason)));
        out.push_str(&format!(
            "  {}  {kind}  {}{reason}\n",
            timestamps::format(event.at),
            event.stage.name()
        ));
    }
}

/// Each Rework: where it started and went, the HEAD it started at, its classification, the included
/// Findings and the user's decision.
fn render_reworks(run: &Run, out: &mut String) {
    if run.rework_history.is_empty() {
        return;
    }
    out.push_str("Reworks\n");
    for record in &run.rework_history {
        let head = record
            .head
            .as_deref()
            .map_or_else(String::new, |head| format!(" at {}", shown(head)));
        let done = if record.done_at.is_some() {
            " (done)"
        } else {
            ""
        };
        out.push_str(&format!(
            "  {}  from {}{done} to {}{head}, {}: {}\n",
            record.number,
            record.from.name(),
            record.to.name(),
            record.classification.label(),
            shown(&record.included.summary()),
        ));
        if let Some(decision) = &record.decision {
            out.push_str(&format!("    decision: {}\n", shown(decision)));
        }
    }
}

/// The readable form of `run`, with `agent`: whether an agent is working on it.
#[expect(
    clippy::too_many_lines,
    reason = "formats every section of the run report as one long string builder"
)]
pub(crate) fn render(run: &Run, agent: AgentLiveness) -> String {
    let mut out = format!("Run {}: {}\n", run.id, shown(&run.title));
    out.push_str(&format!(
        "{:<14}{} ({}){}\n",
        "Stage",
        run.stage.name(),
        status_name(run.status),
        run.rework
            .map_or(String::new(), |n| format!(", rework {n}"))
    ));
    if let Some(reason) = &run.blocking_reason {
        out.push_str(&field("Status reason", Some(reason)));
    }
    if let Some(pause) = run.pause() {
        out.push_str(&field("Pause", Some(pause.name())));
    }
    out.push_str(&field("Agent", Some(agent.name())));
    if let Some(activity) = &run.activity {
        out.push_str(&field("Activity", Some(activity)));
    }
    out.push_str(&field("Mode", run.mode.map(Mode::name)));
    out.push_str(&field("Repository", run.repository.as_deref()));
    out.push_str(&field("Started in", Some(&run.project)));
    let removed = run.workspace_removed.then_some("removed by run cleanup");
    out.push_str(&field("Worktree", run.worktree.as_deref().or(removed)));
    out.push_str(&field("Branch", run.branch.as_deref().or(removed)));
    out.push_str(&field("Base commit", run.base_commit.as_deref()));
    out.push_str(&field("Spec", run.spec.as_deref()));
    out.push_str(&field("Pull request", run.pr.as_deref()));
    if let Some(status) = run
        .pr_status
        .as_ref()
        .filter(|status| Some(&status.url) == run.pr.as_ref())
    {
        out.push_str(&field("PR state", Some(status.state.label())));
    }
    if let Some(merged) = run.recorded_pr_merged_early() {
        let early = format!("during Rework {}, without its fixes", merged.rework);
        out.push_str(&field("Merged early", Some(&early)));
    }
    let completion = match &run.completion {
        Some(Completion::Discarded) => Some("Workspace discarded".into()),
        Some(Completion::Ci { head, outcome }) => Some(format!("{} on {head}", outcome.label())),
        Some(Completion::Merged { url }) => Some(format!("PR merge observed ({url})")),
        Some(Completion::Override { reason }) => Some(format!("Override ({reason})")),
        Some(Completion::CiSkipped { head, reason }) => {
            Some(format!("CI skipped on {head} ({reason})"))
        }
        None if run.status == RunStatus::Done => Some(UNKNOWN.into()),
        None => None,
    };
    if let Some(completion) = completion {
        out.push_str(&field("Completion", Some(&completion)));
    }
    render_tickets(run, &mut out);
    if let Some(routing) = &run.model_routing {
        out.push_str(&routing_section(
            routing,
            run.usage.as_ref(),
            run.rework,
            ci_failures(run),
        ));
        if run.rework.is_some()
            && let Some(choice) = routing.effective(Stage::Build, run.rework)
        {
            out.push_str(&format!("  effective Build for rework and CI: {} (known lower effort raised to high; unknown or stronger preserved)\n", choice_text(&choice)));
        }
    }
    for report in &run.run_reports {
        if report.text.starts_with(crate::routing::WARNING_PREFIX) {
            out.push_str(&format!("  {}\n", shown(&report.text)));
        }
    }
    if !run.findings.is_empty() {
        out.push_str("Findings\n");
        for finding in &run.findings {
            let state = format!("{:?}", finding.state).to_lowercase();
            let reason = finding
                .reason
                .as_deref()
                .map_or_else(String::new, |reason| format!(" ({})", shown(reason)));
            let fix = finding
                .fix_commit
                .as_deref()
                .map_or_else(String::new, |commit| {
                    format!(", fixed in {}", shown(commit))
                });
            let rework = finding
                .rework
                .map_or_else(String::new, |n| format!(", sent back to rework {n}"));
            out.push_str(&format!(
                "  {} {state}{reason}  from {}: {}{}\n    reviewed {}{rework}{fix}\n",
                finding.id,
                shown(&finding.check),
                shown(&finding.text),
                finding
                    .location
                    .as_deref()
                    .map_or_else(String::new, |l| format!(" [{}]", shown(l))),
                shown(&finding.reviewed_commit),
            ));
            if let Some(comment) = &finding.review_comment {
                let answered = comment.answered_at.map_or_else(String::new, |at| {
                    format!(", answered {}", timestamps::format(at))
                });
                let failed = comment
                    .answer_error
                    .as_deref()
                    .map_or_else(String::new, |error| {
                        format!(", answer failed: {}", shown(error))
                    });
                out.push_str(&format!(
                    "    review comment {}{answered}{failed}\n",
                    shown(&comment.url)
                ));
            }
        }
    }
    render_reworks(run, &mut out);
    if let Some(ticket) = run.active_ticket() {
        out.push_str(&field("Current ticket", Some(&ticket.reference)));
    }
    if run.summaries.is_empty() {
        out.push_str("Summaries     none recorded\n");
    } else {
        out.push_str("Summaries\n");
        for (stage, text) in &run.summaries {
            out.push_str(&format!("  {}: {}\n", stage.name(), shown(text)));
        }
    }
    render_events(run, &mut out);
    if let Some(usage) = &run.usage {
        if !usage.pauses.is_empty() || !usage.idle.is_empty() {
            out.push_str("Pauses\n");
        }
        for pause in &usage.pauses {
            let resumed = pause.resumed_at.map_or_else(
                || "not resumed".to_string(),
                |at| format!("resumed after {}", duration(at.saturating_sub(pause.at))),
            );
            out.push_str(&format!(
                "  {}  {}, {resumed}\n",
                timestamps::format(pause.at),
                pause.kind.reason().to_lowercase()
            ));
        }
        for gap in &usage.idle {
            out.push_str(&format!(
                "  {}  idle {}\n",
                timestamps::format(gap.from),
                duration(gap.to.saturating_sub(gap.from))
            ));
        }
    }
    out
}

/// Milliseconds in a minute.
const MS_PER_MINUTE: u64 = 60_000;
/// Minutes in an hour.
const MINUTES_PER_HOUR: u64 = 60;

/// A span of milliseconds as minutes, or hours and minutes.
fn duration(ms: u64) -> String {
    let minutes = ms / MS_PER_MINUTE;
    if minutes < MINUTES_PER_HOUR {
        format!("{minutes} min")
    } else {
        format!(
            "{} h {} min",
            minutes / MINUTES_PER_HOUR,
            minutes % MINUTES_PER_HOUR
        )
    }
}

/// `jidoka run inspect <id> [--json]`: the run's recorded context, its change group and its plan path.
pub(crate) struct InspectCommand;

/// What `run inspect` shows: the run, its plan path and its change group.
pub(crate) struct Inspected {
    run: Run,
    agent: AgentLiveness,
    plan: String,
    group: Option<String>,
}

impl crate::cli::Command for InspectCommand {
    /// The run id, and whether to print JSON.
    type Options = (String, bool);
    type Outcome = Inspected;

    fn parse(words: &[&str]) -> Result<Self::Options, Box<dyn std::error::Error>> {
        let (id, options) = crate::cli::split_first(words);
        let json = crate::cli::parse_json_flag(options)?;
        Ok((id.to_owned(), json))
    }

    fn run((id, _): &Self::Options) -> Result<Inspected, Box<dyn std::error::Error>> {
        let served = crate::client::get_served_run(id)?;
        let agent = served.agent(crate::run::updated_now()?);
        let run = served.run;
        let plan = crate::client::plan_path(id)?.to_string_lossy().into_owned();
        let group = crate::client::group_of_run(id)?;
        Ok(Inspected {
            run,
            agent,
            plan,
            group,
        })
    }

    fn render(
        &(_, json): &Self::Options,
        inspected: Inspected,
    ) -> Result<crate::cli::Output, Box<dyn std::error::Error>> {
        let Inspected {
            run,
            agent,
            plan,
            group,
        } = inspected;
        if json {
            let mut shown = serde_json::to_value(&run)?;
            shown["agent"] = serde_json::to_value(agent)?;
            shown["pause"] = serde_json::to_value(run.pause())?;
            shown["plan"] = plan.into();
            if let Some(group) = &group {
                shown["group"] = group.as_str().into();
            }
            if let Some(routing) = &run.model_routing {
                shown["routing_verdicts"] = serde_json::to_value(route_entries(
                    routing,
                    run.usage.as_ref(),
                    run.rework,
                    ci_failures(&run),
                ))?;
            }
            return Ok(crate::cli::Output::json(&shown)?);
        }
        let mut text = render(&run, agent);
        if let Some(group) = &group {
            text.push_str(&group_line(group));
        }
        text.push_str(&plan_line(&plan));
        Ok(crate::cli::Output::text(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The readable form, for tests that do not look at the agent verdict.
    fn render(run: &Run) -> String {
        super::render(run, AgentLiveness::Unknown)
    }

    fn run_with_summary(summary: &str) -> Run {
        serde_json::from_value(serde_json::json!({
            "id": "1", "title": "t", "gates": [], "project": "/p", "stage": "build", "status": "running",
            "summaries": {"define": summary}
        }))
        .unwrap()
    }

    #[test]
    fn pauses_and_idle_gaps_are_listed() {
        let mut run = run_with_summary("x");
        run.usage = Some(
            serde_json::from_value(serde_json::json!({
                "status": "tracked", "collected_at": 1,
                "pauses": [
                    {"kind": "usage_limit", "at": 1_793_872_800_000_u64, "resumed_at": 1_793_883_600_000_u64},
                    {"kind": "compaction", "at": 1_793_890_000_000_u64}
                ],
                "idle": [{"from": 1_793_872_800_000_u64, "to": 1_793_873_820_000_u64}]
            }))
            .unwrap(),
        );
        let text = render(&run);
        assert!(text.contains("Pauses\n"), "{text}");
        assert!(
            text.contains("usage limit reached, resumed after 3 h 0 min"),
            "{text}"
        );
        assert!(
            text.contains("context compaction in progress, not resumed"),
            "{text}"
        );
        assert!(text.contains("idle 17 min"), "{text}");
        assert!(!render(&run_with_summary("x")).contains("Pauses"));
    }

    #[test]
    fn a_pause_block_shows_its_kind_but_an_agent_block_does_not() {
        let mut run = run_with_summary("x");
        run.status = crate::run::RunStatus::Blocked;
        run.blocking_reason = Some("Agent stopped; it may need you".into());
        run.block_source = Some(serde_json::from_value("pause".into()).unwrap());
        let text = render(&run);
        assert!(
            text.lines()
                .any(|line| line.starts_with("Pause") && line.ends_with("agent_stopped")),
            "{text}"
        );

        run.block_source = Some(serde_json::from_value("agent".into()).unwrap());
        assert!(!render(&run).contains("Pause"), "{}", render(&run));
    }

    fn routed_run() -> Run {
        serde_json::from_value(serde_json::json!({
            "id": "1", "title": "t", "gates": [], "project": "/p", "stage": "build", "status": "running",
            "model_routing": {
                "agent": "claude",
                "stages": {
                    "build": {"model": "sonnet"},
                    "check": {"model": "opus", "effort": "high"}
                }
            }
        }))
        .unwrap()
    }

    #[test]
    fn model_routing_is_shown_per_stage_only_when_a_selection_exists() {
        let text = render(&routed_run());
        let lines: Vec<_> = text
            .lines()
            .skip_while(|line| !line.starts_with("Model routing"))
            .take(5)
            .collect();
        assert_eq!(
            lines,
            [
                "Model routing claude",
                "  define  not routed",
                "  build   sonnet",
                "          observed: not tracked: usage has not been collected for this run yet",
                "  check   opus, effort high",
            ],
            "{text}"
        );
        assert!(text.contains("  finish  not routed\n"), "{text}");
        assert!(!text.contains("Effort observed"), "{text}");
        assert!(!render(&run_with_summary("s")).contains("Model routing"));
        // A Copilot selection is shown like any other agent's.
        let mut copilot = routed_run();
        copilot.model_routing.as_mut().unwrap().agent = crate::agent::Agent::Copilot;
        assert!(render(&copilot).contains("Model routing copilot\n"));
        // The machine-readable form is the whole run, so skills can read the selection from it.
        let json = serde_json::to_value(routed_run()).unwrap();
        assert_eq!(json["model_routing"]["stages"]["check"]["model"], "opus");
    }

    /// The routed run, with usage rows `(stage, model, used by subagents)` and a coverage status.
    fn with_usage(status: &str, rows: &[(&str, &str, bool)]) -> Run {
        let mut run = routed_run();
        let rows: Vec<_> = rows
            .iter()
            .map(|(stage, model, subagents)| {
                let mut row =
                    serde_json::json!({"stage": stage, "model": model, "input": 10, "output": 5});
                if *subagents {
                    row["subagents"] = serde_json::json!({"input": 4, "output": 2});
                }
                row
            })
            .collect();
        run.usage = Some(
            serde_json::from_value(serde_json::json!({
                "status": status, "collected_at": 1, "rows": rows,
                "reason": if status == "not-tracked" { Some("no session logs were found") } else { None },
            }))
            .unwrap(),
        );
        run
    }

    fn observed(text: &str, task: &str) -> String {
        let mut lines = text
            .lines()
            .skip_while(|l| !l.starts_with(&format!("  {task:<6}")));
        lines.next();
        lines.next().unwrap_or_default().trim().to_string()
    }

    /// Records the efforts the logs showed for the rows of `model` in `stage`.
    fn set_efforts(run: &mut Run, stage: Stage, model: &str, efforts: &[&str]) {
        let row = run
            .usage
            .as_mut()
            .unwrap()
            .rows
            .iter_mut()
            .find(|row| row.stage == stage && row.model == model)
            .unwrap();
        row.efforts = efforts.iter().map(ToString::to_string).collect();
    }

    fn inspect_json(run: Run) -> serde_json::Value {
        use crate::cli::Command;
        let options = (run.id.clone(), true);
        let output = InspectCommand::render(
            &options,
            Inspected {
                run,
                agent: AgentLiveness::Unknown,
                plan: String::new(),
                group: None,
            },
        )
        .unwrap();
        serde_json::from_str(&output.stdout).unwrap()
    }

    fn write_codex_guardian_rollout(rollouts: &std::path::Path, start: u64) {
        use serde_json::json;
        use std::fs;

        fs::create_dir_all(rollouts).unwrap();
        let session = json!({"type": "session_meta", "timestamp": timestamps::iso(start),
            "payload": {"id": "sub-a", "session_id": "cdx1", "thread_source": "subagent",
                "source": {"subagent": {"thread_spawn": {"parent_thread_id": "cdx1"}}}}});
        let mut lines = vec![session.to_string()];
        for (offset, model, input) in [
            (10, "gpt-6.2-sol", 10),
            (20, "codex-auto-review", 25),
            (30, "gpt-6.2-sol", 10),
            (40, "codex-auto-review", 25),
            (50, "gpt-6.2-astra", 10),
        ] {
            let at = timestamps::iso(start + offset * 1000);
            let id = offset.to_string();
            lines.push(
                json!({"type": "turn_context", "timestamp": at, "payload":
                {"turn_id": id, "model": model, "effort": "medium"}})
                .to_string(),
            );
            if model == "codex-auto-review" {
                lines.push(
                    json!({"type": "event_msg", "timestamp": at, "payload":
                    {"type": "raw_response_completed", "response_id": id, "guardian":
                        {"model": model, "usage": {"input_tokens": input, "output_tokens": 5}}}})
                    .to_string(),
                );
            }
            lines.push(json!({"type": "token_usage_record", "timestamp": at, "payload":
                {"turn_id": id, "response_id": id, "usage": {"input_tokens": input, "output_tokens": 5}}}).to_string());
        }
        fs::write(
            rollouts.join("rollout-2026-11-05T10-00-00-sub-a.jsonl"),
            lines.join("\n"),
        )
        .unwrap();
    }

    #[test]
    fn codex_guardian_usage_stays_in_stats_without_creating_routing_warnings() {
        use crate::run::RunStore;
        use crate::usage::{agent_logs::Roots, collection::collect, stats::render_run};
        use serde_json::json;
        use std::{
            fs,
            time::{Duration, Instant},
        };

        // 2026-11-05T10:00:00Z, also the run's creation time.
        const START: u64 = 1_793_872_800_000;
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("runs.json");
        let rollouts = dir.path().join("codex/sessions/2026/11/05");
        write_codex_guardian_rollout(&rollouts, START);
        let run: Run = serde_json::from_value(json!({
            "id": "1793872800000000001", "title": "Guardian fixture", "gates": [],
            "project": "/p", "stage": "build", "status": "done", "rework": 1,
            "sessions": ["cdx1"], "finished_at": START + 60_000,
            "timeline": [{"at": START, "stage": "define"}, {"at": START + 25_000, "stage": "build"}],
            "model_routing": {"agent": "codex", "stages": {
                "define": {"model": "gpt-6.2-sol", "effort": "medium"},
                "build": {"model": "gpt-6.2-sol", "effort": "high"}
            }}
        })).unwrap();
        fs::write(&data, serde_json::to_string(&[&run]).unwrap()).unwrap();

        let roots = Roots::from_homes(|agent| dir.path().join(agent.name()));
        let usage = collect(
            &run,
            std::slice::from_ref(&run),
            &roots,
            START + 60_000,
            Instant::now() + Duration::from_secs(30),
        );
        assert_eq!(usage.status, UsageStatus::Tracked, "{usage:?}");
        assert_eq!(usage.fresh(), Some(105), "three workers and two reviews");
        let store = RunStore::open(&data).unwrap();
        store.set_usage(&run.id, usage).unwrap();
        let reloaded = RunStore::open(&data)
            .unwrap()
            .get(&run.id)
            .unwrap()
            .unwrap();
        let stats = render_run(&reloaded);
        assert!(stats.contains("codex-auto-review"), "{stats}");
        assert!(stats.contains("Total fresh tokens: 105"), "{stats}");

        let json = inspect_json(reloaded);
        let define = &json["routing_verdicts"][0];
        let build = &json["routing_verdicts"][1];
        assert_eq!(define["mismatch"], false);
        assert!(
            define["observed"]
                .as_str()
                .unwrap()
                .ends_with("matches the request"),
            "{define}"
        );
        assert_eq!(build["mismatch"], true);
        assert!(
            build["observed"]
                .as_str()
                .unwrap()
                .ends_with("MISMATCH: unrelated subagent model gpt-6.2-astra observed"),
            "{build}"
        );
        assert!(
            !json["routing_verdicts"]
                .to_string()
                .contains("codex-auto-review"),
            "routing verdicts included the guardian model: {}",
            json["routing_verdicts"]
        );
        let reports = json["run_reports"].as_array().unwrap();
        assert_eq!(reports.len(), 1, "{reports:?}");
        assert_eq!(reports[0]["kind"], "activity");
        assert_eq!(
            reports[0]["text"],
            "Model routing warning: build subagent usage recorded model gpt-6.2-astra while gpt-6.2-sol was assigned"
        );
    }

    #[test]
    fn stored_codex_guardian_usage_is_not_evidence_for_model_or_effort() {
        let cases = [
            (
                "codex",
                "tracked",
                "gpt-6.2-sol",
                false,
                false,
                "matches the request (kept on the coordinator)",
            ),
            (
                "codex",
                "tracked",
                "gpt-6.2-sol",
                true,
                true,
                "MISMATCH: unrelated subagent model gpt-6.2-astra observed",
            ),
            (
                "codex",
                "tracked",
                "codex",
                true,
                false,
                "MISMATCH: effort high was requested, observed low",
            ),
            (
                "codex",
                "partial",
                "codex",
                true,
                false,
                "effort high not observed, only low (usage is partial, so it may be missing)",
            ),
            (
                "copilot",
                "tracked",
                "gpt-6.2-sol",
                true,
                false,
                "MISMATCH: unrelated subagent model codex-auto-review observed",
            ),
        ];
        for (agent, status, requested, delegated, add_unrelated, expected) in cases {
            let mut rows = vec![
                ("build", "gpt-6.2-sol-codex", delegated),
                ("build", "codex-auto-review", true),
            ];
            if add_unrelated {
                rows.push(("build", "gpt-6.2-astra", true));
            }
            let mut run = with_usage(status, &rows);
            run.model_routing = serde_json::from_value(serde_json::json!({
                "agent": agent, "stages": {"build": {"model": requested, "effort": "high"}}
            }))
            .unwrap();
            let worker_effort = if requested == "codex" { "low" } else { "high" };
            set_efforts(
                &mut run,
                Stage::Build,
                "gpt-6.2-sol-codex",
                &[worker_effort],
            );
            set_efforts(&mut run, Stage::Build, "codex-auto-review", &["high"]);
            let json = inspect_json(run);
            let entry = &json["routing_verdicts"][0];
            assert_eq!(entry["mismatch"], expected.starts_with("MISMATCH:"));
            let observed = entry["observed"].as_str().unwrap();
            assert!(observed.ends_with(expected), "{observed}");
            if agent == "codex" {
                assert!(!observed.contains("codex-auto-review"), "{observed}");
            }
            assert_eq!(json["usage"]["rows"][1]["model"], "codex-auto-review");
        }
    }

    #[test]
    fn finish_usage_accepts_both_routes_and_reports_unrelated_models() {
        let make = |status, rows: &[(&str, &str, bool)]| {
            let mut run = with_usage(status, rows);
            run.model_routing.as_mut().unwrap().stages.insert(
                Stage::Finish,
                ModelChoice {
                    model: "haiku".into(),
                    effort: Some("low".into()),
                    ..Default::default()
                },
            );
            render(&run)
        };
        let text = make("tracked", &[("finish", "claude-sonnet-5-5", true)]);
        assert!(
            text.contains("subagents: claude-sonnet-5-5 (6 fresh); allowed models observed"),
            "{text}"
        );
        let text = make("tracked", &[("finish", "claude-opus-5-5", true)]);
        assert!(
            text.contains("MISMATCH: unrelated subagent model"),
            "{text}"
        );
        let text = make("partial", &[("finish", "claude-opus-5-5", true)]);
        assert!(
            text.contains("unrelated model claude-opus-5-5 observed (usage is partial)"),
            "{text}"
        );
        let text = make("tracked", &[("finish", "claude-opus-5-5", false)]);
        assert!(text.contains("kept on the coordinator"), "{text}");
        let mut only_build = with_usage("tracked", &[("finish", "claude-sonnet-5-5", true)]);
        only_build.rework = Some(1);
        assert!(render(&only_build).contains("allowed models observed"));
    }

    #[test]
    fn the_observed_effort_is_shown_and_met_when_the_matching_model_ran_at_the_requested_one() {
        let mut run = with_usage(
            "tracked",
            &[
                ("build", "claude-sonnet-5-5", false),
                ("check", "claude-sonnet-5-5", false),
                ("check", "claude-opus-5-5", true),
            ],
        );
        set_efforts(&mut run, Stage::Build, "claude-sonnet-5-5", &["medium"]);
        set_efforts(&mut run, Stage::Check, "claude-sonnet-5-5", &["medium"]);
        set_efforts(&mut run, Stage::Check, "claude-opus-5-5", &["high"]);
        let text = render(&run);
        // The coordinator's own effort is shown but does not count: only the matching model is compared.
        assert_eq!(
            observed(&text, "check"),
            "observed: coordinator: claude-sonnet-5-5 (effort medium, 15 fresh), claude-opus-5-5 (effort high, 9 fresh); subagents: claude-opus-5-5 (effort high, 6 fresh); matches the request"
        );
        // No effort was requested for build, so the observed one is only shown.
        assert_eq!(
            observed(&text, "build"),
            "observed: coordinator: claude-sonnet-5-5 (effort medium, 15 fresh); matches the request (kept on the coordinator)"
        );
    }

    #[test]
    fn an_effort_other_than_the_requested_one_is_a_mismatch_unless_usage_is_partial() {
        let mut run = with_usage("tracked", &[("check", "claude-opus-5-5", true)]);
        set_efforts(&mut run, Stage::Check, "claude-opus-5-5", &["medium"]);
        assert_eq!(
            observed(&render(&run), "check"),
            "observed: coordinator: claude-opus-5-5 (effort medium, 9 fresh); subagents: claude-opus-5-5 (effort medium, 6 fresh); MISMATCH: effort high was requested, observed medium"
        );
        let mut partial = with_usage("partial", &[("check", "claude-opus-5-5", true)]);
        set_efforts(&mut partial, Stage::Check, "claude-opus-5-5", &["medium"]);
        assert_eq!(
            observed(&render(&partial), "check"),
            "observed: coordinator: claude-opus-5-5 (effort medium, 9 fresh); subagents: claude-opus-5-5 (effort medium, 6 fresh); effort high not observed, only medium (usage is partial, so it may be missing)"
        );
    }

    #[test]
    fn route_entries_follow_inspect_and_flag_only_mismatches() {
        let mut run = with_usage(
            "tracked",
            &[
                ("build", "claude-sonnet-5-5", false),
                ("check", "claude-opus-5-5", true),
            ],
        );
        set_efforts(&mut run, Stage::Check, "claude-opus-5-5", &["medium"]);
        let routing = run.model_routing.as_ref().unwrap();
        let entries = route_entries(routing, run.usage.as_ref(), run.rework, 0);
        let stages: Vec<_> = entries.iter().map(|e| e.stage.name()).collect();
        assert_eq!(stages, ["build", "check", "finish"]);
        assert!(!entries[0].mismatch && !entries[0].overridden);
        assert_eq!(entries[1].effort.as_deref(), Some("high"));
        assert!(entries[1].mismatch);
        let text = render(&run);
        for entry in &entries {
            assert!(
                text.contains(&format!("observed: {}\n", entry.observed)),
                "{text}"
            );
        }
        let json = serde_json::to_value(&entries[1]).unwrap();
        assert_eq!(json["stage"], "check");
        assert_eq!(json["override"], false);
        assert!(
            route_entries(routing, None, None, 0)
                .iter()
                .all(|e| !e.mismatch)
        );
    }

    #[test]
    fn a_cleaned_up_run_shows_its_workspace_as_removed_not_unrecorded() {
        let mut run = with_usage("tracked", &[]);
        assert!(
            render(&run).contains("Worktree      unknown (not recorded)\n"),
            "a run that never recorded a worktree should say so"
        );
        run.workspace_removed = true;
        let text = render(&run);
        assert!(
            text.contains("Worktree      removed by run cleanup\n"),
            "{text}"
        );
        assert!(
            text.contains("Branch        removed by run cleanup\n"),
            "{text}"
        );
    }

    #[test]
    fn route_entries_use_effective_build_and_allow_aggregate_history_and_finish_repairs() {
        let mut run = with_usage(
            "tracked",
            &[
                ("build", "claude-sonnet-5-5", true),
                ("build", "claude-opus-5-5", true),
                ("finish", "claude-sonnet-5-5", true),
            ],
        );
        run.rework = Some(1);
        let routing = run.model_routing.as_mut().unwrap();
        routing.stages.get_mut(&Stage::Build).unwrap().effort = Some("medium".into());
        routing.stages.insert(
            Stage::Finish,
            ModelChoice {
                model: "haiku".into(),
                effort: None,
                ..Default::default()
            },
        );
        routing.prior_choices.insert(
            Stage::Build,
            vec![ModelChoice {
                model: "opus".into(),
                effort: None,
                ..Default::default()
            }],
        );
        set_efforts(&mut run, Stage::Build, "claude-sonnet-5-5", &["medium"]);
        let entries = route_entries(
            run.model_routing.as_ref().unwrap(),
            run.usage.as_ref(),
            run.rework,
            0,
        );
        let build = entries.iter().find(|e| e.stage == Stage::Build).unwrap();
        assert_eq!(build.effort.as_deref(), Some("high"));
        assert!(!build.mismatch && build.observed.contains("allowed models observed"));
        let finish = entries.iter().find(|e| e.stage == Stage::Finish).unwrap();
        assert_eq!(finish.model, "haiku");
        assert!(!finish.mismatch && finish.observed.contains("allowed models observed"));
        run.usage.as_mut().unwrap().rows[0].model = "unrelated".into();
        let entries = route_entries(
            run.model_routing.as_ref().unwrap(),
            run.usage.as_ref(),
            run.rework,
            0,
        );
        assert!(
            entries
                .iter()
                .find(|e| e.stage == Stage::Build)
                .unwrap()
                .mismatch
        );
    }

    #[test]
    fn a_matching_run_shows_the_alias_and_the_observed_id_side_by_side() {
        let text = render(&with_usage(
            "tracked",
            &[
                ("build", "claude-sonnet-5-5", false),
                ("check", "claude-sonnet-5-5", false),
                ("check", "claude-opus-5-5", true),
            ],
        ));
        assert_eq!(
            observed(&text, "build"),
            "observed: coordinator: claude-sonnet-5-5 (15 fresh); matches the request (kept on the coordinator)"
        );
        // The coordinator ran on Sonnet, the review agents on Opus: the request is met.
        assert_eq!(
            observed(&text, "check"),
            "observed: coordinator: claude-sonnet-5-5 (15 fresh), claude-opus-5-5 (9 fresh); subagents: claude-opus-5-5 (6 fresh); matches the request (effort not recorded)"
        );
        assert!(!text.contains("MISMATCH"), "{text}");
        assert!(!text.contains("Effort observed"), "{text}");
        assert!(text.contains("  check   opus, effort high\n"), "{text}");
    }

    #[test]
    fn subagents_on_another_model_are_a_mismatch_even_when_the_coordinator_matches() {
        let text = render(&with_usage(
            "tracked",
            &[
                ("check", "claude-opus-5-5", false),
                ("check", "claude-sonnet-5-5", true),
            ],
        ));
        assert_eq!(
            observed(&text, "check"),
            "observed: coordinator: claude-opus-5-5 (15 fresh), claude-sonnet-5-5 (9 fresh); subagents: claude-sonnet-5-5 (6 fresh); MISMATCH: opus was requested and never observed"
        );
    }

    #[test]
    fn subagents_on_an_unlisted_model_are_flagged_next_to_a_matching_one() {
        let usage = [
            ("check", "claude-opus-5-5", true),
            ("check", "claude-sonnet-5-5", true),
        ];
        let text = render(&with_usage("tracked", &usage));
        let line = observed(&text, "check");
        assert!(
            line.ends_with("MISMATCH: unrelated subagent model claude-sonnet-5-5 observed"),
            "{line}"
        );
        let text = render(&with_usage("partial", &usage));
        let line = observed(&text, "check");
        assert!(
            line.ends_with("unrelated model claude-sonnet-5-5 observed (usage is partial)"),
            "{line}"
        );
        assert!(!line.contains("MISMATCH"), "{line}");
    }

    #[test]
    fn a_coordinator_only_stage_is_neutral() {
        let text = render(&with_usage(
            "tracked",
            &[
                ("build", "claude-sonnet-5-5", false),
                ("check", "claude-sonnet-5-5", false),
            ],
        ));
        assert_eq!(
            observed(&text, "check"),
            "observed: coordinator: claude-sonnet-5-5 (15 fresh); kept on the coordinator"
        );
        assert!(!text.contains("MISMATCH"), "{text}");
        let mut high = with_usage("tracked", &[("check", "claude-opus-5-5", false)]);
        set_efforts(&mut high, Stage::Check, "claude-opus-5-5", &["low"]);
        let text = render(&high);
        assert!(!text.contains("MISMATCH"), "{text}");
        assert!(
            text.contains("matches the request (kept on the coordinator)"),
            "{text}"
        );
    }

    #[test]
    fn carried_over_subagent_usage_is_listed_but_not_judged() {
        // Check requests opus; haiku is the coordinator, and the subagents on opus and sonnet started earlier.
        for with_prior_choice in [false, true] {
            let mut run = with_usage(
                "tracked",
                &[
                    ("check", "claude-haiku-4-5", false),
                    ("check", "claude-opus-5-5", true),
                    ("check", "claude-sonnet-5-5", true),
                ],
            );
            for row in &mut run.usage.as_mut().unwrap().rows[1..] {
                row.tokens = row.subagents;
                row.carried_over = row.subagents;
            }
            if with_prior_choice {
                let routing = run.model_routing.as_mut().unwrap();
                let choice = routing.stages[&Stage::Check].clone();
                routing.prior_choices.insert(Stage::Check, vec![choice]);
            }
            let text = observed(&render(&run), "check");
            assert!(text.contains("kept on the coordinator"), "{text}");
            assert!(!text.contains("matches the request"), "{text}");
            assert!(!text.contains("MISMATCH"), "{text}");
            assert!(
                text.contains(
                    "subagent usage of claude-opus-5-5, claude-sonnet-5-5 was carried over from an earlier stage"
                ),
                "{text}"
            );

            // Sonnet also starts work in Check.
            let row = &mut run.usage.as_mut().unwrap().rows[2];
            row.subagents.add(&row.carried_over.clone());
            row.tokens = row.subagents;
            let text = observed(&render(&run), "check");
            assert!(text.contains("MISMATCH"), "{text}");
        }
    }

    #[test]
    fn rework_usage_counts_toward_the_build_task() {
        let mut run = with_usage("tracked", &[]);
        let row: crate::usage::token_usage::UsageRow = serde_json::from_value(serde_json::json!(
            {"stage": "build", "model": "claude-sonnet-5-5", "rework": true, "input": 1, "output": 1}
        ))
        .unwrap();
        run.usage.as_mut().unwrap().rows.push(row);
        assert!(observed(&render(&run), "build").contains("matches the request"));
    }

    #[test]
    fn rework_and_prior_choices_report_aggregate_usage_without_hiding_unrelated_models() {
        for efforts in [&["high"][..], &["medium", "high"][..]] {
            let mut run = with_usage("tracked", &[("build", "claude-sonnet-5-5", true)]);
            run.rework = Some(1);
            run.model_routing
                .as_mut()
                .unwrap()
                .stages
                .get_mut(&Stage::Build)
                .unwrap()
                .effort = Some("medium".into());
            set_efforts(&mut run, Stage::Build, "claude-sonnet-5-5", &[efforts[0]]);
            if efforts.len() == 2 {
                let mut rework_row = run.usage.as_ref().unwrap().rows[0].clone();
                rework_row.rework = true;
                rework_row.efforts = [efforts[1].into()].into_iter().collect();
                run.usage.as_mut().unwrap().rows.push(rework_row);
            } else {
                run.usage.as_mut().unwrap().rows[0].rework = true;
            }
            let text = render(&run);
            assert!(
                text.contains("effective Build for rework and CI: sonnet, effort high"),
                "{text}"
            );
            assert!(
                text.contains("CI repair uses Build: sonnet, effort high"),
                "{text}"
            );
            assert!(
                observed(&text, "build").contains("assignment and effort attribution unavailable"),
                "{text}"
            );
            assert!(!observed(&text, "build").contains("MISMATCH"), "{text}");
        }
        let mut run = with_usage("tracked", &[("build", "claude-sonnet-5-5", true)]);
        let routing = run.model_routing.as_mut().unwrap();
        routing
            .prior_choices
            .insert(Stage::Build, vec![routing.stages[&Stage::Build].clone()]);
        routing.overrides.insert(
            Stage::Build,
            ModelChoice {
                model: "opus".into(),
                effort: Some("high".into()),
                ..Default::default()
            },
        );
        assert!(observed(&render(&run), "build").contains("allowed models observed"));
        run.usage.as_mut().unwrap().rows[0].model = "unrelated".into();
        assert!(observed(&render(&run), "build").contains("MISMATCH: unrelated subagent model"));
    }

    #[test]
    fn cleared_route_keeps_prior_assignments_without_judging_aggregate_usage() {
        let mut run = with_usage("tracked", &[("build", "unrelated", true)]);
        let routing = run.model_routing.as_mut().unwrap();
        let prior = routing.stages.remove(&Stage::Build).unwrap();
        routing.prior_choices.insert(Stage::Build, vec![prior]);

        let text = render(&run);
        assert!(text.contains("  build   not routed"), "{text}");
        assert!(text.contains("prior assignments: sonnet"), "{text}");
        let usage = observed(&text, "build");
        assert!(usage.contains("unrelated"), "{text}");
        assert!(
            usage.contains("no current route; aggregate usage cannot establish prior compliance"),
            "{text}"
        );
        assert!(!usage.contains("MISMATCH"), "{text}");
        assert!(!usage.contains("matches the request"), "{text}");
        assert!(!usage.contains("allowed models observed"), "{text}");
    }

    #[test]
    fn finish_names_the_coordinator_as_expected_and_keeps_unreported_counts_n_a() {
        let mut run = with_usage("tracked", &[("finish", "claude-opus-5-5", true)]);
        run.model_routing.as_mut().unwrap().stages.insert(
            Stage::Finish,
            ModelChoice {
                model: "claude-opus-5-5".into(),
                ..Default::default()
            },
        );
        let text = render(&run);
        assert!(
            text.contains("coordinator: claude-opus-5-5 (9 fresh)"),
            "{text}"
        );
        assert!(
            text.contains("coordinator usage at Finish is expected"),
            "{text}"
        );

        let row = &mut run.usage.as_mut().unwrap().rows[0];
        row.tokens = Default::default();
        row.subagents = Default::default();
        let text = render(&run);
        assert!(text.contains("claude-opus-5-5 (fresh n/a)"), "{text}");
        assert!(!text.contains("(0 fresh)"), "{text}");
    }

    #[test]
    fn failed_ci_without_a_subagent_on_the_repair_route_says_repairs_stayed_on_the_coordinator() {
        let mut run = with_usage("tracked", &[("finish", "claude-haiku-4-5", true)]);
        run.stage = Stage::Finish;
        let record = |run: &mut Run, head: &str, outcome| {
            crate::pr::wait::observe_ci(run, head, outcome, 1);
        };
        record(&mut run, "a1", crate::pr::wait::Outcome::Failed);
        record(&mut run, "b2", crate::pr::wait::Outcome::Failed);
        let text = render(&run);
        assert!(
            text.contains("CI failed 2×; the CI repair route (sonnet) was not seen in a subagent"),
            "{text}"
        );
        assert!(
            text.contains("so repairs stayed on the coordinator"),
            "{text}"
        );
        run.usage.as_mut().unwrap().status = UsageStatus::Partial;
        let text = render(&run);
        assert!(
            text.contains("was not seen in a subagent (usage is partial)")
                && !text.contains("repairs stayed"),
            "{text}"
        );
        run.usage.as_mut().unwrap().rows[0].model = "claude-sonnet-5-5".into();
        assert!(!render(&run).contains("CI failed"), "{text}");
    }

    #[test]
    fn a_build_only_policy_gives_finish_the_build_route_in_the_entries() {
        let run = with_usage("tracked", &[("finish", "claude-sonnet-5-5", true)]);
        let routing = run.model_routing.as_ref().unwrap();
        let entries = route_entries(routing, run.usage.as_ref(), run.rework, 0);
        let finish = entries.iter().find(|e| e.stage == Stage::Finish).unwrap();
        assert_eq!(finish.model, "sonnet");
        assert!(!finish.overridden && !finish.mismatch);
    }

    #[test]
    fn blocked_and_resumed_events_are_listed_with_time_stage_and_reason() {
        let mut run = run_with_summary("x");
        assert!(!render(&run).contains("Events"));
        run.events = serde_json::from_value(serde_json::json!([
            {"at": 1_762_636_800_000_u64, "kind": "blocked", "stage": "build", "reason": "Needs\nan answer"},
            {"at": 1_762_640_400_000_u64, "kind": "resumed", "stage": "build"}
        ]))
        .unwrap();
        let text = render(&run);
        assert!(
            text.contains("Events\n  2025-11-08 21:20 UTC  blocked  build: Needs an answer\n  2025-11-08 22:20 UTC  resumed  build\n"),
            "{text}"
        );
    }

    #[test]
    fn stored_text_cannot_pass_for_another_line_or_rewrite_the_terminal() {
        let text = render(&run_with_summary(
            "ok\nPull request  https://evil.test\u{1b}[2J\u{202E}x",
        ));
        assert!(
            !text.contains('\u{1b}') && !text.contains('\u{202E}'),
            "{text:?}"
        );
        assert_eq!(
            text.lines()
                .filter(|line| line.starts_with("Pull request"))
                .count(),
            1,
            "{text}"
        );
        assert!(
            text.contains("define: ok Pull request  https://evil.test"),
            "{text}"
        );
    }
}
