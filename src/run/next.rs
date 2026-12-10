//! `jidoka run next`: what a run does now, in the order the agent needs it.

use crate::{
    agent::Agent,
    git::Git,
    reviews,
    routing::{ModelChoice, ModelRouting},
    run::gate::{self, AssessmentPurpose, ReviewSelection},
    run::inspect::{choice_text, shown},
    run::{
        Evaluation, ExitOutcome, GateResult, GateStatus, Mode, Run, RunStatus, Stage, StageExit,
        Ticket, TicketStatus,
    },
    stages::{self, Destination, Gate},
};
use serde::Serialize;
use std::collections::BTreeMap;

/// A Gate that is still open, with what satisfies it.
#[derive(Clone, Serialize, Debug, PartialEq, Eq)]
pub(crate) struct OpenGate {
    name: Gate,
    description: &'static str,
    status: GateStatus,
    reason: Option<String>,
}

/// A legal move out of the current Stage.
#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct Move {
    /// `stage`, `done` or `rework`.
    kind: &'static str,
    to: Option<Stage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rework: Option<u32>,
    gates: Vec<OpenGate>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct ReviewEntry {
    name: &'static str,
    reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    gate: Option<Gate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<ModelChoice>,
}

/// The Reviews of the Check stage: those that apply to the diff and those skipped.
#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct Reviews {
    applicable: Vec<ReviewEntry>,
    skipped: Vec<ReviewEntry>,
}

/// What the run's change group asks of its Finish: the shared spec and the conditions the run waits on.
#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct GroupGuidance {
    group: String,
    title: String,
    /// The shared spec's web link; absent for a local file, whose path stays out of pull requests.
    spec: Option<String>,
    prerequisites: Vec<Prerequisite>,
    outstanding: usize,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct Prerequisite {
    id: String,
    description: String,
    status: String,
    cleared: bool,
}

impl GroupGuidance {
    /// The guidance for member `run` of the group in `view`; none when it is not a member.
    pub(crate) fn from_view(view: &crate::groups::GroupView, run: &str) -> Option<Self> {
        let member = view.members.iter().find(|member| member.run == run)?;
        let lower = view.spec.to_ascii_lowercase();
        let web = lower.starts_with("http://") || lower.starts_with("https://");
        let prerequisites: Vec<Prerequisite> = member
            .dependencies
            .iter()
            .map(|dependency| Prerequisite {
                id: dependency.id.clone(),
                description: dependency.description.clone(),
                status: dependency.status.clone(),
                cleared: dependency.cleared,
            })
            .collect();
        Some(Self {
            group: view.id.clone(),
            title: view.title.clone(),
            spec: web.then(|| view.spec.clone()),
            outstanding: prerequisites.iter().filter(|p| !p.cleared).count(),
            prerequisites,
        })
    }
}

#[derive(Serialize, Debug)]
pub(crate) struct Next {
    run: String,
    title: String,
    mode: Mode,
    stage: Stage,
    status: RunStatus,
    rework: Option<u32>,
    instructions: String,
    /// The gates still open on the move to the next Stage.
    gates: Vec<OpenGate>,
    gate_results: Vec<GateResult>,
    stage_exits: Vec<StageExit>,
    checks_unavailable: Option<String>,
    moves: Vec<Move>,
    /// Only in the Check stage.
    checks: Option<Reviews>,
    summaries: BTreeMap<Stage, String>,
    tickets: Vec<Ticket>,
    unticketed_attempt: Option<u64>,
    /// The routed model for this Stage; none when routing is off or leaves the Stage out.
    model: Option<ModelChoice>,
    /// Optional complex choice and Finish's CI repair route.
    complex_model: Option<ModelChoice>,
    ci_model: Option<ModelChoice>,
    model_reason: Option<&'static str>,
    /// Why there is no move, when the run is blocked or done.
    note: Option<String>,
    /// Only in Finish, and only for a run in a change group.
    #[serde(skip_serializing_if = "Option::is_none")]
    group: Option<GroupGuidance>,
    /// Only in Define and Finish, and only when a knowledge repo is configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    knowledge: Option<crate::knowledge::Guidance>,
}

impl Next {
    /// Adds the knowledge repo guidance.
    pub(crate) fn with_knowledge(mut self, knowledge: Option<crate::knowledge::Guidance>) -> Self {
        self.knowledge = knowledge;
        self
    }

    /// Adds the run's change group guidance.
    pub(crate) fn with_group(mut self, group: Option<GroupGuidance>) -> Self {
        self.group = group;
        self
    }
}

fn describe(gate: Gate) -> &'static str {
    match gate {
        Gate::TicketsDone => "every listed ticket is done, or the run declares unticketed work",
        Gate::Verified => "the full verification passed on the head commit",
        Gate::TicketsVerified => {
            "verification passed for each ticket attempt or for the unticketed Build"
        }
        Gate::ChecksRecorded => "every applicable check has a recorded result",
        Gate::NoActionableFindings => {
            "the checks left no actionable findings; otherwise start a Rework"
        }
        Gate::FinishSummary => "a Finish summary is recorded",
        Gate::NoOpenFindings => "no Finding is open",
        Gate::CiPassed => "CI passed on the pull request's head commit, or the project has no CI",
    }
}

fn open(evaluations: Vec<Evaluation>) -> Vec<OpenGate> {
    evaluations
        .into_iter()
        .filter(|gate| gate.status != GateStatus::Passed)
        .map(|gate| OpenGate {
            name: gate.name,
            description: describe(gate.name),
            status: gate.status,
            reason: gate.reason,
        })
        .collect()
}

#[derive(Serialize)]
pub(crate) struct StageGates<'a> {
    stage: Stage,
    rework: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit: Option<&'a ExitOutcome>,
    /// Where the saved exit went; absent for the current pass and for exits saved without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<Stage>,
    gates: Vec<GateDisplay>,
}

#[derive(Serialize)]
struct GateDisplay {
    #[serde(flatten)]
    evaluation: Evaluation,
    description: &'static str,
}

fn gate_display(evaluations: Vec<Evaluation>) -> Vec<GateDisplay> {
    evaluations
        .into_iter()
        .map(|evaluation| GateDisplay {
            description: describe(evaluation.name),
            evaluation,
        })
        .collect()
}

/// Show saved exits and live local results for the current pass.
pub(crate) fn stage_gates(run: &Run, mut current: Vec<Evaluation>) -> Vec<StageGates<'_>> {
    let Some(mode) = run.mode else {
        return Vec::new();
    };
    let history = run.stage_exits.iter().map(|exit| StageGates {
        stage: exit.stage,
        rework: exit.rework,
        exit: Some(&exit.outcome),
        to: exit.to,
        gates: gate_display(exit.gates.clone()),
    });
    let remaining = stages::stages(mode).iter().filter_map(|&stage| {
        let transition = stages::next(mode, stage, RunStatus::Running).ok()?;
        let active = stage == run.stage && run.status != RunStatus::Done;
        if !active && run.stage_exits.iter().any(|exit| exit.stage == stage) {
            return None;
        }
        let gates = if active {
            std::mem::take(&mut current)
        } else {
            transition
                .gates
                .iter()
                .map(|&gate| Evaluation::with_status(gate, GateStatus::Unknown))
                .collect()
        };
        Some(StageGates {
            stage,
            rework: active.then_some(run.rework).flatten(),
            exit: None,
            to: None,
            gates: gate_display(gates),
        })
    });
    history.chain(remaining).collect()
}

include!(concat!(env!("OUT_DIR"), "/stage_chunks.rs"));

/// The bundled stage text at `path` under `stages/`, if there is one.
fn stage_chunk(path: &str) -> Option<&'static str> {
    STAGE_CHUNKS
        .iter()
        .find(|(name, _)| *name == path)
        .map(|(_, bytes)| std::str::from_utf8(bytes).expect("stage chunk is UTF-8"))
}

/// The stage text for a pass that a Rework led into, by its path under `stages/`.
///
/// A Define pass entered through a Rework and the Build pass after it get their own notes; in
/// `jidoka-full`, a Build pass entered straight from a Rework gets the guidance on reopening tickets, and
/// in `jidoka-fast` the guidance on fixing only the Rework's Findings. A Finish pass after a Rework from
/// Finish gets the note on updating the open pull request; `jidoka-fast` has its own, as no review ran.
fn rework_note(run: &Run, mode: Mode) -> Option<&'static str> {
    let reworked = |exit: &StageExit| matches!(exit.outcome, ExitOutcome::Rework { .. });
    let mut exits = run.stage_exits.iter().rev();
    let last = exits.next()?;
    match run.stage {
        Stage::Define if reworked(last) => Some("rework/define.md"),
        Stage::Build if last.stage == Stage::Define && exits.next().is_some_and(reworked) => {
            Some("rework/build-after-define.md")
        }
        Stage::Build if reworked(last) && mode == Mode::Full => Some("full/build-rework.md"),
        Stage::Build if reworked(last) && mode == Mode::Fast => Some("fast/build-rework.md"),
        Stage::Finish
            if run
                .stage_exits
                .iter()
                .any(|exit| exit.stage == Stage::Finish && reworked(exit)) =>
        {
            Some(if mode == Mode::Fast {
                "fast/finish-rework.md"
            } else {
                "rework/finish.md"
            })
        }
        Stage::Define | Stage::Build | Stage::Check | Stage::Finish => None,
    }
}

/// `agent` is the run's coding agent when known; `routing` is the agent only when this stage is routed;
/// `rework_note` is the path of the note for a pass a Rework led into.
fn instructions(
    mode: Mode,
    stage: Stage,
    agent: Option<Agent>,
    routing: Option<Agent>,
    rework_note: Option<&str>,
) -> String {
    let mode_dir = match mode {
        Mode::Fast => "fast",
        Mode::Balanced => "balanced",
        Mode::Full => "full",
    };
    let mut output = stage_chunk(&format!("{mode_dir}/{}.md", stage.name()))
        .unwrap_or("No instructions for this stage in this mode.")
        .to_owned();
    if let Some(note) = rework_note {
        output.push_str("\n\n");
        output.push_str(stage_chunk(note).expect("rework note is bundled"));
    }
    let shared: &[&str] = match stage {
        Stage::Define => &["define-rules", "tracker-setup"],
        Stage::Build => &["verification", "skill-change"],
        Stage::Check => &["verification", "committing-for-check", "check-review"],
        Stage::Finish => &["finish", "pull-request-and-ci"],
    };
    let routed = routing.map(|agent| match agent {
        Agent::Claude => "routing-claude",
        Agent::Codex => "routing-codex",
        Agent::Copilot => "routing-copilot",
    });
    let stage_routing = routing.map(|_| match stage {
        Stage::Define => "routing-define",
        Stage::Build => "routing-build",
        Stage::Check => "routing-check",
        Stage::Finish => "routing-finish",
    });
    // Every stage starts with stage-reporting. Only Codex needs its approval rules right after it;
    // show them when the agent is unknown too.
    let codex_approvals = matches!(agent, None | Some(Agent::Codex)).then_some("codex-approvals");
    for name in std::iter::once("stage-reporting")
        .chain(codex_approvals)
        .chain(shared.iter().copied())
        .chain(routing.map(|_| "stage-routing"))
        .chain(routed)
        .chain(stage_routing)
    {
        let path = format!("jidoka-procedures/chunks/{name}.md");
        let chunk = crate::install::bundled_skill_text(&path).expect("shared procedure is bundled");
        output.push_str("\n\n");
        output.push_str(chunk);
    }
    output
}

pub(crate) fn reviews_for(
    mode: Mode,
    selection: &reviews::Selection,
    routing: Option<&ModelRouting>,
) -> Reviews {
    Reviews {
        applicable: selection
            .applicable
            .iter()
            .map(|a| ReviewEntry {
                name: a.review.name,
                gate: Some(a.review.gate.gate()),
                model: a
                    .review
                    .model_route
                    .and_then(|stage| routing.and_then(|r| r.choice_for(stage)))
                    .cloned(),
                reason: match &a.reason {
                    reviews::Reason::Floor => format!("{} always runs it", mode.name()),
                    reviews::Reason::Triggered { path } => format!("{} changed", shown(path)),
                },
            })
            .collect(),
        skipped: selection
            .skipped
            .iter()
            .map(|s| ReviewEntry {
                name: s.review.name,
                gate: None,
                model: None,
                reason: s.reason.clone(),
            })
            .collect(),
    }
}

/// The Rework move `run next` lists; it goes to Build, and outside `jidoka-fast` its hint names `--to define`.
fn rework_move(run: &Run, mode: Mode) -> Option<Move> {
    let rework = stages::rework(mode, run.stage, run.status, Stage::Build).ok()?;
    run.open_findings().next()?;
    let Destination::Stage(stage) = rework.to else {
        return None;
    };
    Some(Move {
        kind: "rework",
        to: Some(stage),
        rework: Some(crate::run::next_rework(run.rework).ok()?),
        gates: Vec::new(),
    })
}

fn recorded_gate_results(run: &Run) -> Vec<GateResult> {
    run.gates
        .iter()
        .filter(|r| {
            r.stage == run.stage
                && (r.rework == run.rework
                    || (r.gate == Gate::TicketsVerified
                        && run.tickets.iter().any(|ticket| {
                            r.ticket.as_deref() == Some(&ticket.reference)
                                && r.work_attempt == Some(ticket.work_attempt)
                        })))
        })
        .cloned()
        .collect()
}

/// Builds stage guidance and the moves available to the run.
///
/// # Errors
///
/// Returns a message when the run has no recorded mode.
pub(crate) fn build(run: &Run, git: &dyn Git) -> Result<Next, String> {
    let mode = run.mode.ok_or_else(|| {
        "the run has no recorded mode; record it with `jidoka run update <id> --mode <mode>`"
            .to_string()
    })?;
    let mut moves = Vec::new();
    let mut gates = Vec::new();
    let mut note = None;
    let assessment = gate::assess_local(run, git, AssessmentPurpose::Guidance);
    match assessment.transition {
        Ok(transition) => {
            gates = open(assessment.evaluations);
            let (kind, to) = match transition.to {
                Destination::Stage(stage) => ("stage", Some(stage)),
                Destination::Done => ("done", None),
            };
            moves.push(Move {
                kind,
                to,
                rework: None,
                gates: gates.clone(),
            });
            moves.extend(rework_move(run, mode));
        }
        Err(reason) if takes_late_review(run) => {
            note = Some(format!(
                "{reason}, but its pull request can still take review follow-ups: record them as Findings and start a Rework, as \"After the run is done\" in the instructions says"
            ));
            moves.extend(rework_move(run, mode));
        }
        Err(reason) => note = Some(reason),
    }
    let (selection, checks_unavailable) = match &assessment.reviews {
        ReviewSelection::NotApplicable => (None, None),
        ReviewSelection::Unavailable(reason) => (None, Some(reason.clone())),
        ReviewSelection::Selected { selection, .. } => (Some(selection), None),
    };
    Ok(Next {
        run: run.id.clone(),
        title: run.title.clone(),
        mode,
        stage: run.stage,
        status: run.status,
        rework: run.rework,
        instructions: stage_instructions(run, mode, selection),
        gates,
        gate_results: recorded_gate_results(run),
        stage_exits: run.stage_exits.clone(),
        checks_unavailable,
        moves,
        checks: selection.map(|selection| reviews_for(mode, selection, run.model_routing.as_ref())),
        summaries: run.summaries.clone(),
        tickets: run.tickets.clone(),
        unticketed_attempt: run.unticketed_attempt,
        model: run
            .model_routing
            .as_ref()
            .and_then(|r| r.effective(run.stage, run.rework)),
        complex_model: run
            .model_routing
            .as_ref()
            .and_then(|r| r.complex.get(&run.stage))
            .cloned(),
        ci_model: (run.stage == Stage::Finish)
            .then(|| {
                run.model_routing
                    .as_ref()
                    .and_then(|r| r.effective(Stage::Build, run.rework))
            })
            .flatten(),
        model_reason: (run.stage == Stage::Build
            && run.rework.is_some()
            && run
                .model_routing
                .as_ref()
                .is_some_and(|r| r.choice_for(Stage::Build).is_some()))
        .then_some("Build rework; known lower effort raised to high"),
        note,
        group: None,
        knowledge: None,
    })
}

/// Whether `run` is done but its pull request can still take review follow-ups, which continue the run (ADR-0044).
fn takes_late_review(run: &Run) -> bool {
    run.status == RunStatus::Done && run.check_takes_late_review().is_ok()
}

fn stage_instructions(run: &Run, mode: Mode, selection: Option<&reviews::Selection>) -> String {
    // A done run gets the Finish instructions only while a review follow-up can still continue it.
    if run.status == RunStatus::Done && !takes_late_review(run) {
        return String::new();
    }
    let mut stage_instructions = instructions(
        mode,
        run.stage,
        run.model_routing.as_ref().map(|routing| routing.agent),
        run.model_routing
            .as_ref()
            .filter(|routing| {
                routing.choice_for(run.stage).is_some()
                    || (run.stage == Stage::Finish && routing.choice_for(Stage::Build).is_some())
            })
            .map(|routing| routing.agent),
        rework_note(run, mode),
    );
    if let Some(selection) = selection {
        for applicable in &selection.applicable {
            stage_instructions.push_str("\n\n");
            stage_instructions.push_str(applicable.review.instructions);
        }
    }
    stage_instructions
}

fn render_tickets(next: &Next, out: &mut String) {
    if next.unticketed_attempt.is_some() {
        out.push_str("\nTickets: unticketed work\n");
    } else if !next.tickets.is_empty() {
        out.push_str("\nTickets\n");
        for ticket in &next.tickets {
            let mark = match ticket.status {
                TicketStatus::Pending => "pending",
                TicketStatus::InProgress => "in-progress",
                TicketStatus::Done => "done",
            };
            out.push_str(&format!(
                "  [{mark}] {} {}\n",
                shown(&ticket.reference),
                shown(&ticket.title)
            ));
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "formats every section of the next-step instructions as one long string builder"
)]
pub(crate) fn render(next: &Next) -> String {
    let mut out = format!("Run {}: {}\n", next.run, shown(&next.title));
    out.push_str(&format!(
        "Stage {} ({}), {}{}\n",
        next.stage.name(),
        match next.status {
            RunStatus::Running => "running",
            RunStatus::Blocked => "blocked",
            RunStatus::Done => "done",
        },
        next.mode.name(),
        next.rework
            .map_or(String::new(), |n| format!(", rework {n}"))
    ));
    match &next.model {
        Some(choice) => out.push_str(&format!("Model {}\n", choice_text(choice))),
        None => out.push_str("Model not routed\n"),
    }
    if let Some(reason) = next.model_reason {
        out.push_str(&format!(
            "  {reason} (stronger or unknown effort preserved)\n"
        ));
    }
    if let Some(choice) = &next.complex_model {
        out.push_str(&format!("Complex option {}\n", choice_text(choice)));
    }
    if next.stage == Stage::Finish {
        let route = next
            .ci_model
            .as_ref()
            .map_or("not routed".into(), choice_text);
        out.push_str(&format!("CI repair model {route}\n"));
    }
    if !next.instructions.is_empty() {
        out.push_str(&format!("\nInstructions\n  {}\n", next.instructions));
    }
    out.extend(next.group.as_ref().map(render_group));
    out.extend(next.knowledge.as_ref().map(|knowledge| {
        format!(
            "\nKnowledge repo checkout: {}\n\n{}\n",
            shown(&knowledge.path),
            knowledge.instructions.trim_end()
        )
    }));
    if let Some(reason) = &next.checks_unavailable {
        out.push_str(&format!(
            "\nCheck selection unavailable: {}\n",
            shown(reason)
        ));
    }
    if let Some(checks) = &next.checks {
        out.push_str("\nChecks\n");
        for entry in &checks.applicable {
            out.push_str(&format!(
                "  run   {} ({})\n",
                entry.name,
                shown(&entry.reason)
            ));
            if let Some(gate) = entry.gate {
                out.push_str(&format!("        gate: {}\n", gate.name()));
            }
            if let Some(model) = &entry.model {
                out.push_str(&format!("        model: {}\n", choice_text(model)));
            }
        }
        for entry in &checks.skipped {
            out.push_str(&format!(
                "  skip  {} ({})\n",
                entry.name,
                shown(&entry.reason)
            ));
        }
    }
    if !next.gate_results.is_empty() {
        out.push_str("\nRecorded gate results\n");
        for result in &next.gate_results {
            render_result(&mut out, result, "  ");
        }
    }
    render_exits(&mut out, &next.stage_exits);
    if let Some(note) = &next.note {
        out.push_str(&format!("\nNo move: {note}\n"));
    }
    for mv in &next.moves {
        let target = mv.to.map_or("done", Stage::name);
        out.push_str(&format!("\nMove to {target} ({})\n", mv.kind));
        if let Some(number) = mv.rework {
            let (to, destination) = if next.mode == Mode::Fast {
                ("", "a jidoka-fast Rework returns to build only")
            } else {
                (
                    "[--to <build|define>] ",
                    "--to define needs a behavior Finding and --decision",
                )
            };
            out.push_str(&format!(
                "  Rework {number}: jidoka run rework {} {to}--finding <id>=<wording|behavior> ... [--decision <text>] (one for each open Finding; {destination})\n",
                next.run
            ));
        } else {
            out.push_str(&format!("  with: jidoka run advance {}\n", next.run));
        }
        if mv.gates.is_empty() {
            out.push_str("  no gates\n");
        }
        for gate in &mv.gates {
            out.push_str(&format!(
                "  {}  {}: {}\n",
                gate_status_label(gate.status),
                gate.name.name(),
                gate.reason
                    .as_deref()
                    .map_or_else(|| gate.description.to_owned(), shown)
            ));
        }
    }
    render_tickets(next, &mut out);
    if !next.summaries.is_empty() {
        out.push_str("\nSummaries\n");
        for (stage, text) in &next.summaries {
            out.push_str(&format!("  {}: {}\n", stage.name(), shown(text)));
        }
    }
    out
}

fn render_result(out: &mut String, result: &GateResult, indent: &str) {
    out.push_str(&format!(
        "{indent}{}  {}{}{}{}{}{}\n",
        if result.passed { "pass" } else { "fail" },
        result.gate.name(),
        result
            .check
            .as_ref()
            .map_or(String::new(), |s| format!(" (check {})", shown(s))),
        result
            .ticket
            .as_ref()
            .map_or(String::new(), |s| format!(" (ticket {})", shown(s))),
        result
            .work_attempt
            .map_or(String::new(), |attempt| format!(" (attempt {attempt})")),
        result
            .commit
            .as_ref()
            .map_or(String::new(), |commit| format!(" at {}", shown(commit))),
        result
            .evidence
            .as_ref()
            .map_or(String::new(), |s| format!(": {}", shown(s)))
    ));
}

fn gate_status_label(status: GateStatus) -> &'static str {
    match status {
        GateStatus::Open => "open",
        GateStatus::Failed => "failed",
        GateStatus::Passed => "passed",
        GateStatus::AwaitingLiveCheck => "awaiting live check",
        GateStatus::Bypassed => "bypassed",
        GateStatus::Unknown => "unknown",
    }
}

fn render_exits(out: &mut String, exits: &[StageExit]) {
    if exits.is_empty() {
        return;
    }
    out.push_str("\nRecorded stage exits\n");
    for exit in exits {
        let pass = exit
            .rework
            .map_or_else(String::new, |n| format!(" (Rework {n})"));
        let outcome = match &exit.outcome {
            ExitOutcome::Accepted => "Accepted".to_string(),
            ExitOutcome::Override { reason } => format!("Override ({})", shown(reason)),
            ExitOutcome::Merged { url } => format!("PR merge observed ({})", shown(url)),
            ExitOutcome::Rework { number, included } => format!(
                "Started Rework {number} from {} to {} ({})",
                exit.stage.name(),
                // Stage exits saved before they stored a destination came from Reworks to Build.
                exit.to.unwrap_or(Stage::Build).name(),
                shown(&included.summary())
            ),
        };
        out.push_str(&format!("  {}{pass}: {outcome}\n", exit.stage.name()));
        for gate in &exit.gates {
            let status = gate_status_label(gate.status);
            out.push_str(&format!("    {}: {status}\n", gate.name.name()));
            if let Some(detail) = &gate.detail {
                out.push_str(&format!("      {}\n", shown(detail)));
            }
            for result in &gate.results {
                render_result(out, result, "      ");
            }
        }
    }
}

/// The change group section of `run next`.
fn render_group(group: &GroupGuidance) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "\nChange group {}: {}\n",
        group.group,
        shown(&group.title)
    ));
    match &group.spec {
            Some(spec) => out.push_str(&format!("  Spec  {}\n", shown(spec))),
            None => out.push_str(
                "  Spec  a local file: describe the prerequisites in the pull request and leave its path out\n",
            ),
        }
    if group.prerequisites.is_empty() {
        out.push_str("  Prerequisites  none\n");
    } else {
        out.push_str(&format!(
            "  Prerequisites  {} outstanding of {}\n",
            group.outstanding,
            group.prerequisites.len()
        ));
        for item in &group.prerequisites {
            out.push_str(&format!(
                "    {}  {}  {} - {}\n",
                item.id,
                if item.cleared { "clear  " } else { "pending" },
                shown(&item.description),
                shown(&item.status)
            ));
        }
    }
    out
}

pub(crate) fn parse_options(options: &[&str]) -> Result<bool, String> {
    match options {
        [] => Ok(false),
        ["--json"] => Ok(true),
        _ => Err("Invalid arguments.".to_string()),
    }
}

/// `jidoka run next <id> [--json]`: the run's current stage, its instructions and the moves it allows.
pub(crate) struct NextCommand;

impl crate::cli::Command for NextCommand {
    /// The run id, and whether to print JSON.
    type Options = (String, bool);
    type Outcome = Next;

    fn parse(words: &[&str]) -> Result<Self::Options, Box<dyn std::error::Error>> {
        let (id, options) = crate::cli::split_first(words);
        let json = parse_options(options).map_err(crate::cli::usage_error)?;
        crate::client::check_run_id(id)?;
        Ok((id.to_owned(), json))
    }

    fn run((id, _): &Self::Options) -> Result<Next, Box<dyn std::error::Error>> {
        next_for(id)
    }

    fn render(
        &(_, json): &Self::Options,
        next: Next,
    ) -> Result<crate::cli::Output, Box<dyn std::error::Error>> {
        Ok(crate::cli::Output::json_or_text(json, &next, || {
            render(&next)
        })?)
    }
}

/// The `run next` data of run `id`, read from the dashboard; the changed paths are read only in Check.
pub(crate) fn next_for(id: &str) -> Result<Next, Box<dyn std::error::Error>> {
    let run = crate::client::get_run(id)?;
    let next = build(&run, &crate::git::ReadOnlyGit)?;
    // Only Finish uses the group, so other stages never ask the dashboard for it.
    let group =
        if run.stage == crate::run::Stage::Finish && run.status != crate::run::RunStatus::Done {
            group_guidance(id)?
        } else {
            None
        };
    // Define and Finish carry the knowledge repo guidance, only when one is configured.
    let knowledge = if matches!(
        run.stage,
        crate::run::Stage::Define | crate::run::Stage::Finish
    ) && run.status != crate::run::RunStatus::Done
    {
        match crate::knowledge::load() {
            Ok(setting) => crate::knowledge::Guidance::for_setting(&setting),
            // A stale setting must not stop run work; `jidoka knowledge show` reports the same problem.
            Err(problem) => {
                eprintln!("Knowledge repo guidance skipped: {problem}");
                None
            }
        }
    } else {
        None
    };
    Ok(next.with_group(group).with_knowledge(knowledge))
}

/// The change group guidance for run `id`, read from the dashboard; none for an ungrouped run.
fn group_guidance(id: &str) -> Result<Option<GroupGuidance>, Box<dyn std::error::Error>> {
    let Some(group) = crate::client::group_of_run(id)? else {
        return Ok(None);
    };
    let bytes =
        crate::client::api_get(&crate::client::address()?, &format!("/api/groups/{group}"))?;
    let view: crate::groups::GroupView = serde_json::from_slice(&bytes)?;
    Ok(GroupGuidance::from_view(&view, id))
}

#[cfg(test)]
mod tests;
