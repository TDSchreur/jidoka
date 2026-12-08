//! The requests of `jidoka run gate` and `jidoka run advance`, and their options.
//!
//! They are what the CLI sends to the dashboard server; the server handles an advance request here too.

use crate::{
    git::Git,
    pr::host::PrHost,
    run::{
        AdvanceMetadata, Exit, MAX_NOTE_BYTES, RunStore, SummariesUpdate, check_text,
        validate_agent_homes, validate_sessions,
    },
    stages::Gate,
};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, collections::BTreeMap};

/// A gate result as an agent reports it with `jidoka run gate`.
#[derive(Deserialize, Serialize)]
pub(crate) struct Record {
    pub(crate) gate: Gate,
    pub(crate) passed: bool,
    pub(crate) evidence: Option<String>,
    #[serde(default)]
    pub(crate) check: Option<String>,
    /// The commit the CLI verified, for `verified` and `tickets-verified`: the result is refused unless the
    /// worktree HEAD is still this commit, so it cannot be bound to another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) commit: Option<String>,
}

fn parse_options(options: &[&str]) -> Result<(Option<String>, Option<String>), String> {
    let mut evidence = None;
    let mut check = None;
    let mut remaining = options;
    while !remaining.is_empty() {
        match remaining {
            ["--evidence", text, rest @ ..] if evidence.is_none() => {
                evidence = Some((*text).to_string());
                remaining = rest;
            }
            ["--check", name, rest @ ..] if check.is_none() => {
                check = Some((*name).to_string());
                remaining = rest;
            }
            _ => return Err("Use --check <name> and/or --evidence <text>".into()),
        }
    }
    Ok((check, evidence))
}

/// The requested stage transition and metadata to save with it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AdvanceRequest {
    #[serde(default)]
    pub(crate) force: bool,
    /// Skips only the live CI gate when leaving Finish; the other gates still apply.
    #[serde(default)]
    pub(crate) skip_ci: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) activity: Option<String>,
    #[serde(flatten)]
    pub(super) summaries: SummariesUpdate,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) sessions: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) agent_homes: BTreeMap<String, String>,
}

impl AdvanceRequest {
    fn validate(&self) -> Result<(), String> {
        self.override_reason()?;
        if let Some(activity) = &self.activity {
            check_text("Activity", activity, MAX_NOTE_BYTES)?;
        }
        self.summaries.validate()?;
        validate_sessions(&self.sessions)?;
        validate_agent_homes(&self.agent_homes)
    }

    /// Advances run `id` in `store`, forced or once the exit gates pass.
    ///
    /// The request's metadata is saved with the Stage exit; leaving Finish also needs an open pull request at
    /// the worktree HEAD with passing CI, unless the CI outcome is skipped.
    ///
    /// # Errors
    ///
    /// Returns a message when the request is invalid, a gate or CI has not passed, the run is missing or
    /// changed while checking, or the run cannot be saved.
    pub(crate) fn advance(
        self,
        store: &RunStore,
        id: &str,
        git: &dyn Git,
        host: &dyn PrHost,
    ) -> Result<(), String> {
        self.validate()?;
        let overridden = self.override_reason()?.map(str::to_owned);
        let (force, skip_ci) = (self.force, self.skip_ci);
        let metadata = AdvanceMetadata {
            activity: self.activity,
            summaries: self.summaries,
            sessions: self.sessions,
            agent_homes: self.agent_homes,
        };
        let seen = Cell::new(None);
        let advanced = store.advance(id, metadata, |run| match overridden {
            Some(reason) if force => Ok(Exit::Override { reason }),
            Some(reason) if skip_ci => {
                let reason = &reason;
                super::exit_with(run, git, super::CiCheck::Skip { host, reason })
            }
            _ => super::accepted_exit(run, git, host, &seen),
        });
        // A refused advance leaves the run unchanged, so the verdict the gate saw is recorded here.
        if advanced.is_err()
            && let Some((head, outcome)) = seen.take()
        {
            // The refusal is the result; a failed record is only logged.
            if let Err(error) = store.record_ci_outcome(id, &head, outcome) {
                eprintln!("Could not record the CI outcome of run {id}: {error}");
            }
        }
        advanced
    }

    /// The reason for a forced advance or a skipped CI check, or `None` for a normal advance.
    ///
    /// # Errors
    ///
    /// Returns a message when `force` or `skip_ci` and a nonempty `reason` do not come together, or when
    /// both are set.
    pub(crate) fn override_reason(&self) -> Result<Option<&str>, String> {
        let reason = self.reason.as_deref().map(str::trim);
        let option = match (self.force, self.skip_ci) {
            (true, true) => return Err("--force and --skip-ci cannot be combined".into()),
            (true, false) => "--force",
            (false, true) => "--skip-ci",
            (false, false) => {
                return match reason {
                    None => Ok(None),
                    Some(_) => Err("--reason is only for --force or --skip-ci".into()),
                };
            }
        };
        match reason {
            Some(reason) if !reason.is_empty() => Ok(Some(reason)),
            _ => Err(format!("{option} needs a nonempty --reason \"<text>\"")),
        }
    }
}

/// What `jidoka run advance <id> [options]` was asked to do.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct AdvanceOptions {
    pub(crate) request: AdvanceRequest,
    pub(crate) json: bool,
}

/// Reads the options of `run advance`: `--summary <stage>=<text>`, `--activity <text>`,
/// `--json`, `--force --reason <text>` and `--skip-ci --reason <text>`, in any order and each at most once.
///
/// # Errors
///
/// Returns a message for an unknown or repeated option, a missing value, or `--force` or `--skip-ci` without a reason.
fn parse_advance_options(options: &[&str]) -> Result<AdvanceOptions, String> {
    let mut parsed = AdvanceOptions::default();
    let mut seen: Vec<&str> = Vec::new();
    let mut rest = options.iter().copied();
    while let Some(option) = rest.next() {
        if seen.contains(&option) {
            return Err(format!("{option} is given more than once"));
        }
        let mut value = || {
            rest.next()
                .filter(|value| !value.starts_with("--") || value.contains(char::is_whitespace))
                .ok_or_else(|| format!("{option} needs a value"))
        };
        match option {
            "--summary" => {
                let summary = value()?;
                parsed
                    .request
                    .summaries
                    .parse_option(option, &mut || Ok(&summary))?;
            }
            "--activity" => parsed.request.activity = Some(value()?.to_owned()),
            "--reason" => parsed.request.reason = Some(value()?.to_owned()),
            "--force" => parsed.request.force = true,
            "--skip-ci" => parsed.request.skip_ci = true,
            "--json" => parsed.json = true,
            _ => return Err(format!("Unknown option {option}")),
        }
        seen.push(option);
    }
    parsed.request.validate()?;
    Ok(parsed)
}

/// What `jidoka run gate` was asked to do.
pub(crate) enum GateRequest {
    /// Record the pass or fail the agent reports.
    Record(Record),
    /// Run the project's verification for `verified` or `tickets-verified` and record its result.
    Verify(Gate),
}

/// `jidoka run gate <id> <gate> <pass|fail> [--check <name>] [--evidence <text>]` records a gate result;
/// `jidoka run gate <id> verified|tickets-verified` runs the project's verification and records its result.
pub(crate) struct GateCommand;

impl crate::cli::Command for GateCommand {
    /// The run id and what to do.
    type Options = (String, GateRequest);
    /// The verification that ran, for `verified` and `tickets-verified`.
    type Outcome = Option<super::verify::Verification>;

    fn parse(words: &[&str]) -> Result<Self::Options, Box<dyn std::error::Error>> {
        let [id, gate, rest @ ..] = words else {
            return Err(crate::cli::usage_error("Invalid arguments.").into());
        };
        crate::client::check_run_id(id)?;
        let gate: Gate = serde_json::from_value(serde_json::Value::String((*gate).to_string()))
            .map_err(|_| "Unknown gate")?;
        if super::verify::runs_verification(gate) {
            let name = gate.name();
            return match rest {
                [] => Ok(((*id).to_owned(), GateRequest::Verify(gate))),
                ["pass" | "fail", ..] => Err(format!(
                    "Jidoka runs the project's verification command for {name} and records pass or fail itself; run `jidoka run gate {id} {name}` without pass or fail"
                )
                .into()),
                _ => Err(format!(
                    "{name} takes no options: Jidoka runs the verification command from .jidoka/jidoka.toml and writes the evidence itself; run `jidoka run gate {id} {name}`"
                )
                .into()),
            };
        }
        let [result, options @ ..] = rest else {
            return Err("Use pass or fail".into());
        };
        let passed = match *result {
            "pass" => true,
            "fail" => false,
            _ => return Err("Use pass or fail".into()),
        };
        let (check, evidence) = parse_options(options)?;
        let record = Record {
            gate,
            passed,
            evidence,
            check,
            commit: None,
        };
        Ok(((*id).to_owned(), GateRequest::Record(record)))
    }

    fn run((id, request): &Self::Options) -> Result<Self::Outcome, Box<dyn std::error::Error>> {
        let route = format!("/api/runs/{id}/gate");
        match request {
            GateRequest::Record(record) => {
                crate::client::post(&route, &serde_json::to_vec(record)?)?;
                Ok(None)
            }
            GateRequest::Verify(gate) => {
                let run = crate::client::get_run(id)?;
                let logs = crate::client::verification_logs_dir(id)?;
                let verification = super::verify::verify_and_record(
                    &run,
                    *gate,
                    &logs,
                    &crate::git::RealGit,
                    |record| {
                        let body =
                            serde_json::to_vec(&record).map_err(|error| error.to_string())?;
                        crate::client::post(&route, &body)
                            .map(drop)
                            .map_err(|error| error.to_string())
                    },
                )?;
                Ok(Some(verification))
            }
        }
    }

    fn render(
        (id, request): &Self::Options,
        verification: Self::Outcome,
    ) -> Result<crate::cli::Output, Box<dyn std::error::Error>> {
        let (GateRequest::Verify(gate), Some(verification)) = (request, verification) else {
            return Ok(crate::cli::Output::text(format!(
                "Gate recorded for run {id}\n"
            )));
        };
        let name = gate.name();
        let evidence = &verification.evidence;
        if verification.passed {
            return Ok(crate::cli::Output::text(format!(
                "{name} passed for run {id}: {evidence}\n"
            )));
        }
        let tail = verification.tail.unwrap_or_default();
        Ok(crate::cli::Output::text(format!("{tail}\n"))
            .failed(format!("{name} failed for run {id}: {evidence}")))
    }
}

/// `jidoka run advance <id> [options]`: leaves the current Stage, then shows the new one as `run next` does.
pub(crate) struct AdvanceCommand;

impl crate::cli::Command for AdvanceCommand {
    type Options = (String, AdvanceOptions);
    /// The new stage. Reading it can fail after the run moved on, which the output still reports.
    type Outcome = Result<crate::run::next::Next, Box<dyn std::error::Error>>;

    fn parse(words: &[&str]) -> Result<Self::Options, Box<dyn std::error::Error>> {
        let (id, options) = crate::cli::split_first(words);
        crate::client::check_run_id(id)?;
        let parsed = parse_advance_options(options).map_err(crate::cli::usage_error)?;
        Ok((id.to_owned(), parsed))
    }

    fn run((id, parsed): &Self::Options) -> Result<Self::Outcome, Box<dyn std::error::Error>> {
        let mut request = parsed.request.clone();
        let sessions = crate::run::begin::current_agent_sessions();
        request.sessions = sessions.iter().map(|session| session.id.clone()).collect();
        request.agent_homes = crate::run::begin::agent_homes(&sessions);
        crate::client::post(
            &format!("/api/runs/{id}/advance"),
            &serde_json::to_vec(&request)?,
        )?;
        Ok(crate::run::next::next_for(id))
    }

    fn render(
        (id, parsed): &Self::Options,
        next: Self::Outcome,
    ) -> Result<crate::cli::Output, Box<dyn std::error::Error>> {
        if parsed.json {
            return Ok(crate::cli::Output::json(&next?)?);
        }
        let advanced = crate::cli::Output::text(format!("Advanced run {id}\n\n"));
        Ok(match next {
            Ok(next) => {
                crate::cli::Output::text(advanced.stdout + &crate::run::next::render(&next))
            }
            Err(error) => advanced.failed(error),
        })
    }
}
