//! `jidoka run gate <id> verified|tickets-verified`: Jidoka runs the project's verification command on the
//! run's clean worktree HEAD and records pass or fail from its exit status.
//!
//! This runs in the CLI, in the agent's environment, not in the dashboard server. The server only stores the
//! result, and refuses it when the worktree HEAD is no longer the commit that was verified.

use super::{
    Record,
    local::{MAX_EVIDENCE_BYTES, check_verification_applies},
};
use crate::{
    git::Git,
    run::Run,
    stages::Gate,
    verification::{self, Outcome, RunError, Scope},
};
use std::{
    path::{Path, PathBuf},
    process,
};

/// How many lines of the log a failed verification prints: enough to see the error, few enough not to spend
/// an agent's tokens on a long build log.
pub(crate) const TAIL_LINES: usize = 40;

/// A verification that ran and whose result was recorded.
#[derive(Debug)]
pub(crate) struct Verification {
    pub(crate) passed: bool,
    /// What was recorded as the gate's evidence: the command, how it ended, its duration and the log.
    pub(crate) evidence: String,
    /// The last [`TAIL_LINES`] lines of the log, only when the verification failed.
    pub(crate) tail: Option<String>,
}

/// Whether Jidoka runs the verification for `gate` instead of taking a pass or fail from the agent.
pub(crate) fn runs_verification(gate: Gate) -> bool {
    matches!(gate, Gate::Verified | Gate::TicketsVerified)
}

/// Runs the verification for `gate` on the worktree of `run` and hands the result to `send`, which records it.
///
/// Nothing runs or is recorded when the gate does not apply, the worktree has uncommitted changes or
/// `.jidoka/jidoka.toml` names no command. The log goes to a new file in `logs`. The result is bound to the HEAD
/// read before the command started and is discarded when HEAD changed meanwhile. When Jidoka is interrupted
/// while the command runs, the command is stopped and Jidoka exits with
/// [`verification::INTERRUPTED_EXIT_CODE`] without recording anything.
///
/// # Errors
///
/// Returns a message for each of those refusals, when git or the command cannot be run, and when `send`
/// fails.
pub(crate) fn verify_and_record(
    run: &Run,
    gate: Gate,
    logs: &Path,
    git: &dyn Git,
    send: impl FnOnce(Record) -> Result<(), String>,
) -> Result<Verification, String> {
    check_verification_applies(run, gate)?;
    let worktree = Path::new(
        run.worktree
            .as_deref()
            .ok_or("Record the run's worktree first")?,
    );
    require_clean(worktree, git)?;
    // `.jidoka/` is not committed, so the worktree has none: read the main checkout's.
    let main_checkout = run
        .repository
        .clone()
        .or_else(|| crate::repository::canonical_repository(worktree));
    let setup = main_checkout.as_deref().map_or(worktree, Path::new);
    let config = verification::read_config(setup)?;
    let scope = if gate == Gate::TicketsVerified {
        Scope::Ticket
    } else {
        Scope::Full
    };
    let command = config.command(scope);
    let head = run.worktree_head(git)?;
    let log = log_path(logs, gate)?;
    let shown = shown_command(command, &log)?;
    eprintln!(
        "Running `{}` in {} (log: {})",
        command.join(" "),
        worktree.display(),
        log.display()
    );
    let outcome = match verification::run(command, worktree, &log, config.timeout(), &[]) {
        Ok(outcome) => outcome,
        Err(RunError::Failed(message)) => return Err(message),
        Err(RunError::Interrupted) => {
            eprintln!(
                "Verification interrupted; nothing recorded (log: {})",
                log.display()
            );
            process::exit(verification::INTERRUPTED_EXIT_CODE);
        }
    };
    if run.worktree_head(git)? != head {
        return Err(format!(
            "The worktree HEAD changed while verification ran, so the result was discarded; run `jidoka run gate {} {}` again",
            run.id,
            gate.name()
        ));
    }
    let evidence = evidence(&shown, &outcome, config.timeout().as_secs() / 60, &log);
    send(Record {
        gate,
        passed: outcome.success,
        evidence: Some(evidence.clone()),
        check: None,
        commit: Some(head),
    })?;
    let tail = (!outcome.success).then(|| {
        verification::log_tail(&log, TAIL_LINES).unwrap_or_else(|error| {
            format!("(the log {} could not be read: {error})", log.display())
        })
    });
    Ok(Verification {
        passed: outcome.success,
        evidence,
        tail,
    })
}

/// Refuses a worktree with uncommitted changes, tracked or untracked (ignored files do not count), so the
/// recorded commit is exactly what was verified.
fn require_clean(worktree: &Path, git: &dyn Git) -> Result<(), String> {
    let changes = git
        .git(worktree, &["--no-optional-locks", "status", "--porcelain"])
        .map_err(|error| format!("Could not read the worktree status: {error}"))?;
    if changes.is_empty() {
        return Ok(());
    }
    Err(format!(
        "The worktree {} has uncommitted changes, so its HEAD is not what would be verified; commit them, or ignore files the build creates, and run the gate again:\n{changes}",
        worktree.display()
    ))
}

/// A new log file for one attempt at `gate`, named after the gate and the time.
fn log_path(logs: &Path, gate: Gate) -> Result<PathBuf, String> {
    let now = crate::run::updated_now().map_err(|error| error.to_string())?;
    Ok(logs.join(format!("{}-{now}.log", gate.name())))
}

/// Room in the evidence for everything but the command and the log path: the quotes, `; log ` and the
/// longest way the command can end, such as "was ended by a signal after <seconds>s".
const EVIDENCE_FRAME_BYTES: usize = 80;

/// The command as the evidence names it, shortened with "…" when the evidence would otherwise go over
/// [`MAX_EVIDENCE_BYTES`], so a result is never refused after the verification ran.
///
/// # Errors
///
/// Returns a message when the log path alone leaves no room for evidence.
fn shown_command(command: &[String], log: &Path) -> Result<String, String> {
    let text = command.join(" ");
    let budget = MAX_EVIDENCE_BYTES
        .checked_sub(log.display().to_string().len() + EVIDENCE_FRAME_BYTES)
        .ok_or_else(|| {
            format!(
                "The log path {} is too long to record as evidence",
                log.display()
            )
        })?;
    Ok(shortened(text, budget))
}

/// `text` when it fits in `budget` bytes, else cut at a character boundary and ended with "…" to fit.
pub(crate) fn shortened(text: String, budget: usize) -> String {
    if text.len() <= budget {
        return text;
    }
    let mut end = budget.saturating_sub('…'.len_utf8());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// The recorded evidence, such as ``"`make check` exited 0 in 12.3s; log /data/logs/7/verified-1.log"``.
fn evidence(command: &str, outcome: &Outcome, timeout_minutes: u64, log: &Path) -> String {
    let ended = if outcome.timed_out {
        format!("timed out after {timeout_minutes} minutes")
    } else {
        let seconds = outcome.duration.as_secs_f64();
        match outcome.exit_code {
            Some(code) => format!("exited {code} in {seconds:.1}s"),
            None => format!("was ended by a signal after {seconds:.1}s"),
        }
    };
    format!("`{command}` {ended}; log {}", log.display())
}

#[cfg(test)]
mod tests;
