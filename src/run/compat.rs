//! `jidoka run compat <id>`: Jidoka runs the project's contract-diff command, such as `oasdiff breaking` or
//! `cargo semver-checks`, on the run's worktree against its base commit and records the outcome as an
//! activity run report.
//!
//! The compatibility Review runs it before `jidoka-compat-review`; a failure is evidence of a break, which the
//! agent records as a Finding unless the spec approves it.

use crate::{
    git::Git,
    run::{
        MAX_TEXT_BYTES, Run,
        gate::{TAIL_LINES, shortened},
    },
    verification::{self, CONFIG_FILE, Outcome, RunError},
};
use std::{
    path::{Path, PathBuf},
    process,
};

/// The placeholder in a `[compat]` argument that is replaced by the run's base commit.
const BASE_PLACEHOLDER: &str = "{base}";

/// The environment variable that carries the run's base commit to the command.
const BASE_VARIABLE: &str = "JIDOKA_BASE_COMMIT";

/// How many characters of a commit the report shows: enough to tell commits apart in one repository.
const SHORT_COMMIT_CHARS: usize = 12;

/// Room in the report for everything but the command and the log path: the words around them, two short
/// commits and the longest way the command can end, such as "was ended by a signal after <seconds>s".
const REPORT_FRAME_BYTES: usize = 150;

/// What `jidoka run compat` found.
#[derive(Debug)]
pub(crate) enum Compat {
    /// The main checkout's `.jidoka/jidoka.toml`, at this path, has no `[compat]` table; nothing ran.
    NotConfigured(PathBuf),
    /// The command ran and its outcome was recorded.
    Ran(CompatRun),
}

/// A compatibility command that ran and whose outcome was recorded.
#[derive(Debug)]
pub(crate) struct CompatRun {
    /// Whether the command exited 0: it found no break.
    pub(crate) passed: bool,
    /// The recorded run report: the command, how it ended, the base, HEAD and the log.
    pub(crate) report: String,
    /// The last [`TAIL_LINES`] lines of the log.
    pub(crate) tail: String,
}

/// Runs the `[compat]` command on the worktree of `run` and hands the run report to `send`, which records it.
///
/// Nothing runs or is recorded when the main checkout's `.jidoka/jidoka.toml` has no `[compat]` table. Every
/// `{base}` in the command's arguments is replaced by the run's base commit, which the command also gets as
/// `JIDOKA_BASE_COMMIT`. The log goes to a new file in `logs`. When Jidoka is interrupted while the command
/// runs, the command is stopped and Jidoka exits with [`verification::INTERRUPTED_EXIT_CODE`] without
/// recording anything.
///
/// # Errors
///
/// Returns a message when the run has no worktree or base commit, the configuration is invalid, git or the
/// command cannot be run, and when `send` fails.
pub(crate) fn compat_and_record(
    run: &Run,
    logs: &Path,
    git: &dyn Git,
    send: impl FnOnce(&str) -> Result<(), String>,
) -> Result<Compat, String> {
    let worktree = Path::new(
        run.worktree
            .as_deref()
            .ok_or("Record the run's worktree first")?,
    );
    // `.jidoka/` is not committed, so the worktree has none: read the main checkout's.
    let main_checkout = run
        .repository
        .clone()
        .or_else(|| crate::repository::canonical_repository(worktree));
    let setup = main_checkout.as_deref().map_or(worktree, Path::new);
    let Some(config) = verification::read_compat_config(setup)? else {
        return Ok(Compat::NotConfigured(setup.join(CONFIG_FILE)));
    };
    let base = run.base_commit.as_deref().ok_or_else(|| {
        format!(
            "Run {} has no base commit, so there is nothing to compare against; record it with `jidoka run update {} --base-commit <sha>`",
            run.id, run.id
        )
    })?;
    let configured = config.command();
    let command: Vec<String> = configured
        .iter()
        .map(|argument| argument.replace(BASE_PLACEHOLDER, base))
        .collect();
    let head = run.worktree_head(git)?;
    let log = log_path(logs)?;
    let shown = shown_command(configured, &log)?;
    eprintln!(
        "Running `{}` in {} (log: {})",
        command.join(" "),
        worktree.display(),
        log.display()
    );
    let environment = [(BASE_VARIABLE, base)];
    let outcome = match verification::run(&command, worktree, &log, config.timeout(), &environment)
    {
        Ok(outcome) => outcome,
        Err(RunError::Failed(message)) => return Err(message),
        Err(RunError::Interrupted) => {
            eprintln!(
                "Compatibility command interrupted; nothing recorded (log: {})",
                log.display()
            );
            process::exit(verification::INTERRUPTED_EXIT_CODE);
        }
    };
    let ended = ended(&outcome, config.timeout().as_secs() / 60);
    let report = format!(
        "Compatibility command `{shown}` {ended} against base {} at HEAD {}; log {}",
        short(base),
        short(&head),
        log.display()
    );
    send(&report)?;
    let tail = verification::log_tail(&log, TAIL_LINES)
        .unwrap_or_else(|error| format!("(the log {} could not be read: {error})", log.display()));
    Ok(Compat::Ran(CompatRun {
        passed: outcome.success,
        report,
        tail,
    }))
}

/// A new log file for one run of the command, named after the time.
fn log_path(logs: &Path) -> Result<PathBuf, String> {
    let now = crate::run::updated_now().map_err(|error| error.to_string())?;
    Ok(logs.join(format!("compat-{now}.log")))
}

/// The configured command as the report names it: control characters, which a run report refuses, become
/// spaces, and it is shortened with "…" so the report fits in [`MAX_TEXT_BYTES`].
///
/// # Errors
///
/// Returns a message when the log path alone leaves no room for the report.
fn shown_command(command: &[String], log: &Path) -> Result<String, String> {
    let text: String = command
        .join(" ")
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let budget = MAX_TEXT_BYTES
        .checked_sub(log.display().to_string().len() + REPORT_FRAME_BYTES)
        .ok_or_else(|| {
            format!(
                "The log path {} is too long to record in a run report",
                log.display()
            )
        })?;
    Ok(shortened(text, budget))
}

/// How the command ended, such as "exited 1 in 2.0s".
fn ended(outcome: &Outcome, timeout_minutes: u64) -> String {
    if outcome.timed_out {
        return format!("timed out after {timeout_minutes} minutes");
    }
    let seconds = outcome.duration.as_secs_f64();
    match outcome.exit_code {
        Some(code) => format!("exited {code} in {seconds:.1}s"),
        None => format!("was ended by a signal after {seconds:.1}s"),
    }
}

/// The first [`SHORT_COMMIT_CHARS`] characters of `commit`.
fn short(commit: &str) -> &str {
    commit
        .char_indices()
        .nth(SHORT_COMMIT_CHARS)
        .map_or(commit, |(end, _)| &commit[..end])
}

/// `jidoka run compat <id>` runs the project's `[compat]` command and records its outcome on the run.
pub(crate) struct CompatCommand;

impl crate::cli::Command for CompatCommand {
    /// The run id.
    type Options = String;
    type Outcome = Compat;

    fn parse(words: &[&str]) -> Result<Self::Options, Box<dyn std::error::Error>> {
        let [id] = words else {
            return Err(crate::cli::usage_error("Invalid arguments.").into());
        };
        crate::client::check_run_id(id)?;
        Ok((*id).to_owned())
    }

    fn run(id: &Self::Options) -> Result<Self::Outcome, Box<dyn std::error::Error>> {
        let run = crate::client::get_run(id)?;
        let logs = crate::client::verification_logs_dir(id)?;
        let compat = compat_and_record(&run, &logs, &crate::git::RealGit, |report| {
            crate::client::report(id, &["--run-report", "activity", report]).map(drop)
        })?;
        Ok(compat)
    }

    fn render(
        id: &Self::Options,
        compat: Self::Outcome,
    ) -> Result<crate::cli::Output, Box<dyn std::error::Error>> {
        let ran = match compat {
            Compat::NotConfigured(path) => {
                return Ok(crate::cli::Output::text(format!(
                    "No compatibility command is configured in {} (no [compat] table); nothing ran or was recorded. Review compatibility with jidoka-compat-review alone.\n",
                    path.display()
                )));
            }
            Compat::Ran(ran) => ran,
        };
        let output = crate::cli::Output::text(format!("{}\n", ran.tail));
        let report = &ran.report;
        if ran.passed {
            return Ok(crate::cli::Output::text(format!(
                "{}Compatibility command passed for run {id}: {report}\n",
                output.stdout
            )));
        }
        Ok(output.failed(format!(
            "Compatibility command failed for run {id}: {report}\nRecord each break it reports as a Finding under `compatibility` unless the spec's Compatibility section approves it; when the tool itself failed rather than reporting a break, fix the command or say so in the compatibility review."
        )))
    }
}

#[cfg(test)]
mod tests;
