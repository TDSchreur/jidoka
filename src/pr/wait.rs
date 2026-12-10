//! `jidoka pr wait`: the options and the outcome of watching the checks of a run's pull request. The pull
//! request host watches them (`PrHost::watch`).

use crate::{pr::state::PrState, run::inspect::shown};
use serde::Serialize;
use std::time::{Duration, Instant};

/// Time, so that tests never sleep.
pub(crate) trait Clock {
    fn elapsed(&self) -> Duration;
    fn sleep(&self, duration: Duration);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Outcome {
    Passed,
    Failed,
    Cancelled,
    Timeout,
    HeadChanged,
    NoCi,
    NotOpen,
}

impl Outcome {
    /// The exit status of the command. 1 is left for problems with the tools or the run.
    pub(crate) fn exit_code(self) -> u8 {
        match self {
            Outcome::Passed => 0,
            Outcome::Failed => 2,
            Outcome::Cancelled => 3,
            Outcome::Timeout => 4,
            Outcome::HeadChanged => 5,
            Outcome::NoCi => 6,
            Outcome::NotOpen => 7,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum BaseState {
    UpToDate,
    Behind,
    Conflicts,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct CheckResult {
    pub(crate) name: String,
    pub(crate) bucket: String,
    pub(crate) link: String,
}

/// Whether the same check also fails on the pull request's base branch; `Unknown` when the host cannot
/// tell, never a guess.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum BaseResult {
    Failing,
    Passing,
    Unknown,
}

/// A failed check, with the end of its log when it could be fetched.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Failure {
    pub(crate) name: String,
    pub(crate) link: String,
    pub(crate) base_result: BaseResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) excerpt: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Waited {
    pub(crate) outcome: Outcome,
    pub(crate) exit_code: u8,
    pub(crate) pull_request: String,
    pub(crate) head: String,
    /// The head commit the pull request has now, when it changed while waiting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) new_head: Option<String>,
    pub(crate) base: BaseState,
    pub(crate) checks: Vec<CheckResult>,
    /// The failed checks, when the outcome is `failed`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) failures: Vec<Failure>,
    /// The state the pull request had when the wait ended. Not part of the JSON output.
    #[serde(skip)]
    pub(crate) state: PrState,
}

/// How long to wait for the checks when the caller says nothing.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// The longest `--timeout` that is accepted.
const MAX_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug)]
pub(crate) struct Options {
    pub(crate) timeout: Duration,
    /// Return `failed` at the first failing check instead of waiting for the others.
    pub(crate) fail_fast: bool,
    /// The commit the run's branch has on origin, when its worktree is on that commit. Right after a push,
    /// the host can report the previous head for a few seconds; the wait gives it a short grace to catch up.
    pub(crate) pushed_head: Option<String>,
    /// End the wait at once, as `not-open`, when the pull request is a draft, so a caller that needs a pull
    /// request ready for review does not watch its checks first.
    pub(crate) ready_only: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            fail_fast: false,
            pushed_head: None,
            ready_only: false,
        }
    }
}

/// Seconds in a minute, the `m` unit of `--timeout`.
const SECONDS_PER_MINUTE: u64 = 60;
/// Seconds in an hour, the `h` unit of `--timeout`.
const SECONDS_PER_HOUR: u64 = 3600;

/// A failing check's name is cut to this many characters so one long matrix name cannot flood the dashboard.
const MAX_CHECK_NAME_CHARS: usize = 50;

/// `90s`, `30m`, `2h` or a plain number of seconds, from one second to 24 hours.
fn parse_duration(text: &str) -> Result<Duration, String> {
    let invalid =
        || format!("Invalid --timeout {text:?}: use a number with s, m or h, such as 90s or 30m");
    let (digits, unit) = match text.chars().last() {
        Some('s') => (&text[..text.len() - 1], 1),
        Some('m') => (&text[..text.len() - 1], SECONDS_PER_MINUTE),
        Some('h') => (&text[..text.len() - 1], SECONDS_PER_HOUR),
        _ => (text, 1),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    let seconds = digits
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(unit))
        .ok_or_else(invalid)?;
    let duration = Duration::from_secs(seconds);
    if duration.is_zero() || duration > MAX_TIMEOUT {
        return Err(format!(
            "Invalid --timeout {text:?}: use between 1 second and 24 hours"
        ));
    }
    Ok(duration)
}

/// `[--timeout <duration>] [--fail-fast] [--json]` in any order: the options of `jidoka pr wait`, and
/// whether to print JSON.
pub(crate) fn parse_options(options: &[&str]) -> Result<(Options, bool), String> {
    let (mut parsed, mut json, mut timeout_given) = (Options::default(), false, false);
    let mut args = options.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "--json" if !json => json = true,
            "--fail-fast" if !parsed.fail_fast => parsed.fail_fast = true,
            "--timeout" if !timeout_given => {
                timeout_given = true;
                parsed.timeout = parse_duration(args.next().copied().unwrap_or(""))?;
            }
            other => return Err(format!("Unknown or repeated option {other}")),
        }
    }
    Ok((parsed, json))
}

/// The real clock.
pub(crate) struct RealClock(pub(crate) Instant);

impl Clock for RealClock {
    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }
    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// The outcome of `waited` as the run's activity.
pub(crate) fn activity_text(waited: &Waited) -> String {
    match waited.outcome {
        Outcome::Passed => "CI passed".into(),
        Outcome::Failed => format!("CI failed: {}", failed_names(&waited.checks)),
        Outcome::Cancelled => "CI cancelled".into(),
        Outcome::Timeout => "CI timed out".into(),
        Outcome::HeadChanged => "Head commit changed while waiting for CI".into(),
        Outcome::NoCi => "No CI checks".into(),
        Outcome::NotOpen => {
            merged_text(waited).unwrap_or_else(|| "Pull request is not open".into())
        }
    }
}

/// The names of the failed checks, a few of them; a matrix can fail dozens of jobs and the dashboard
/// needs no more.
fn failed_names(checks: &[CheckResult]) -> String {
    let names: Vec<String> = checks
        .iter()
        .filter(|check| check.bucket == "fail")
        .map(|check| {
            shown(&check.name)
                .chars()
                .take(MAX_CHECK_NAME_CHARS)
                .collect()
        })
        .collect();
    let more = names.len().saturating_sub(3);
    let listed = names[..names.len() - more].join(", ");
    if more > 0 {
        format!("{listed} and {more} more")
    } else {
        listed
    }
}

/// What the checks of a pull request that merged at the watched head said: `Passed`, `Failed` or
/// `Cancelled` once they all ended, `None` while one is still pending, when there are none, or when the
/// pull request did not merge.
pub(crate) fn merged_verdict(waited: &Waited) -> Option<Outcome> {
    if waited.outcome != Outcome::NotOpen || waited.state != PrState::Merged {
        return None;
    }
    let any = |bucket: &str| waited.checks.iter().any(|check| check.bucket == bucket);
    if any("pending") || waited.checks.iter().all(|check| check.bucket == "skipping") {
        return None;
    }
    if any("fail") {
        Some(Outcome::Failed)
    } else if any("cancel") {
        Some(Outcome::Cancelled)
    } else {
        Some(Outcome::Passed)
    }
}

/// The first line for a pull request that merged while its checks were watched; `None` without checks.
fn merged_text(waited: &Waited) -> Option<String> {
    if waited.state != PrState::Merged || waited.checks.is_empty() {
        return None;
    }
    let total = waited.checks.len();
    Some(match merged_verdict(waited) {
        Some(Outcome::Passed) => format!("Pull request merged after all {total} checks passed"),
        Some(Outcome::Failed) => format!(
            "Pull request merged with failed checks: {}",
            failed_names(&waited.checks)
        ),
        Some(_) => "Pull request merged with cancelled checks".into(),
        None => {
            let pending = waited
                .checks
                .iter()
                .filter(|check| check.bucket == "pending")
                .count();
            if pending == 0 {
                return None;
            }
            format!("Pull request merged with {pending} of {total} checks still running")
        }
    })
}

/// The commit `branch` has on origin, when the worktree's `HEAD` is that commit; `None` otherwise, or when
/// git cannot tell. It is only a hint for the wait, so a git problem is not reported.
pub(crate) fn pushed_head(worktree: &std::path::Path, branch: &str) -> Option<String> {
    let rev =
        |name: &str| crate::git::run(worktree, &["rev-parse", "--verify", "--quiet", name]).ok();
    let head = rev("HEAD^{commit}")?;
    (rev(&format!("refs/remotes/origin/{branch}^{{commit}}"))? == head).then_some(head)
}

/// The outcome and what the agent needs to act on it, as text.
pub(crate) fn render(waited: &Waited) -> String {
    let mut out = format!("{}\n", activity_text(waited));
    out.push_str(&format!(
        "  Pull request: {}\n  Head commit: {}\n",
        shown(&waited.pull_request),
        shown(&waited.head.chars().take(7).collect::<String>())
    ));
    if let Some(new_head) = &waited.new_head {
        out.push_str(&format!(
            "  Head commit now: {}. Watch the new commit with `jidoka pr wait` again.\n",
            shown(&new_head.chars().take(7).collect::<String>())
        ));
    }
    for check in &waited.checks {
        out.push_str(&format!(
            "  {:<9} {}  {}\n",
            shown(&check.bucket),
            shown(&check.name),
            shown(&check.link)
        ));
    }
    for failure in &waited.failures {
        match failure.base_result {
            BaseResult::Failing => out.push_str(&format!(
                "  {} also fails on the base branch.\n",
                shown(&failure.name)
            )),
            BaseResult::Passing => out.push_str(&format!(
                "  {} passes on the base branch.\n",
                shown(&failure.name)
            )),
            BaseResult::Unknown => out.push_str(&format!(
                "  {}: base result unknown.\n",
                shown(&failure.name)
            )),
        }
        if let Some(text) = &failure.excerpt {
            out.push_str(&format!("  End of the log of {}:\n", shown(&failure.name)));
            for line in text.lines() {
                out.push_str(&format!("    | {}\n", shown(line)));
            }
        }
    }
    // The base state says nothing when the pull request is not open or its head moved.
    if matches!(waited.outcome, Outcome::NotOpen | Outcome::HeadChanged) {
        return out;
    }
    out.push_str(match waited.base {
        BaseState::UpToDate => "  The branch is up to date with its base.\n",
        BaseState::Behind => {
            "  The branch is behind its base: merge the base into it before calling the pull request ready.\n"
        }
        BaseState::Conflicts => {
            "  The branch conflicts with its base: resolve it before calling the pull request ready.\n"
        }
        BaseState::Unknown => "  The host has not said whether the branch is behind its base; check it before calling the pull request ready.\n",
    });
    out
}

/// Whether `outcome` is a verdict of CI itself, as opposed to a wait that ended without one.
pub(crate) fn is_ci_verdict(outcome: Outcome) -> bool {
    matches!(
        outcome,
        Outcome::Passed | Outcome::Failed | Outcome::Cancelled | Outcome::NoCi
    )
}

/// Adds the CI outcome seen on `head` to `run`; returns whether the run changed.
///
/// The same head and outcome count once in a row, so polling does not count one failure twice. `pr wait`
/// and the CI gate both record through here.
pub(crate) fn observe_ci(run: &mut crate::run::Run, head: &str, outcome: Outcome, at: u64) -> bool {
    let repeat = run
        .ci_outcomes
        .last()
        .is_some_and(|last| last.head == head && last.outcome == outcome);
    if !is_ci_verdict(outcome) || repeat || run.ci_outcomes.len() >= crate::run::MAX_CI_OUTCOMES {
        return false;
    }
    run.ci_outcomes.push(crate::run::CiObservation {
        at,
        stage: run.stage,
        head: head.to_owned(),
        outcome,
    });
    true
}

/// Where `pr wait` records what it sees: the Jidoka server, or a fake in tests.
///
/// It records the run's activity, the CI outcome, and the state of a pull request that is no longer open.
pub(crate) trait WaitRecorder: crate::pr::state::PrStateRecorder {
    fn activity(&self, id: &str, text: &str) -> Result<(), String>;
    /// Records the CI outcome seen on `head`.
    fn ci_outcome(&self, id: &str, head: &str, outcome: Outcome) -> Result<(), String>;
}

/// Watches the CI of the pull request of `run` on `host`.
///
/// While it waits, a running run's activity follows the
/// wait; when the pull request turns out not to be open, the run follows what happened to it. A problem
/// recording either is shown through `progress` and does not end the wait.
#[expect(
    clippy::too_many_arguments,
    reason = "the wait reads the host and the worktree and reports through the recorder, clock and progress, each faked in tests"
)]
pub(crate) fn wait(
    run: &crate::run::Run,
    options: &Options,
    host: &dyn crate::pr::host::PrHost,
    git: &dyn crate::git::Git,
    recorder: &dyn WaitRecorder,
    clock: &dyn Clock,
    progress: &mut dyn FnMut(&str),
) -> Result<Waited, String> {
    let url = run.pr.as_deref().ok_or(
        "The run has no pull request recorded. Open it, record it with `jidoka run update <id> --pr <url>`, and try again.",
    )?;
    let id = run.id.as_str();
    // The run's activity follows the wait, keeping its status. Only a running run is updated.
    let running = matches!(run.status, crate::run::RunStatus::Running);
    let progress = std::cell::RefCell::new(progress);
    let mut reported_failure = false;
    let mut activity = |text: &str| {
        if running
            && let Err(error) = recorder.activity(id, text)
            && !reported_failure
        {
            reported_failure = true;
            (progress.borrow_mut())(&format!("The run's activity could not be updated: {error}"));
        }
    };
    let waited = host
        .watch(url, options, clock, &mut activity, &mut |text| {
            (progress.borrow_mut())(text);
        })
        .map_err(|problem| problem.0)?;
    // A pull request that merged at the watched head keeps the verdict its checks gave.
    let verdict = if is_ci_verdict(waited.outcome) {
        Some(waited.outcome)
    } else {
        merged_verdict(&waited)
    };
    if let Some(verdict) = verdict
        && let Err(error) = recorder.ci_outcome(id, &waited.head, verdict)
    {
        (progress.borrow_mut())(&format!("The CI outcome could not be recorded: {error}"));
    }
    if waited.outcome == Outcome::NotOpen {
        // The wait only reports that the pull request is gone; the run follows what happened to it.
        let checked_at = crate::run::updated_now().map_err(|error| error.to_string())?;
        let merged = waited.state == PrState::Merged;
        let worktree = if merged {
            crate::pr::state::worktree_in_merge(run, &waited.head, git)
        } else {
            crate::pr::state::WorktreeInMerge::Contained
        };
        let applied = crate::pr::state::apply(
            recorder,
            id,
            url,
            waited.state,
            worktree.clone(),
            checked_at,
        );
        let followed = match applied {
            Ok(changed) => {
                let left_out = (changed && merged)
                    .then(|| crate::pr::state::rework_left_out(run, &worktree))
                    .flatten()
                    .map(|(_, reason)| reason);
                crate::pr::state::describe(waited.state, changed, left_out.as_deref())
                    .trim_end_matches('\n')
                    .to_owned()
            }
            Err(error) => format!("The run could not be updated: {error}"),
        };
        (progress.borrow_mut())(&followed);
    }
    Ok(waited)
}

/// `jidoka pr wait <run-id>`: watches the CI of the run's pull request and prints the outcome.
///
/// The exit status is the outcome's; 1 is a problem with the tools or the run.
pub(crate) struct WaitCommand;

impl crate::cli::Command for WaitCommand {
    /// The run id, the wait's options, and whether to print JSON.
    type Options = (String, Options, bool);
    type Outcome = Waited;

    fn parse(words: &[&str]) -> Result<Self::Options, Box<dyn std::error::Error>> {
        let (id, options) = crate::cli::split_first(words);
        let (parsed, json) = parse_options(options).map_err(crate::cli::usage_error)?;
        crate::client::check_run_id(id)?;
        Ok((id.to_owned(), parsed, json))
    }

    fn run((id, options, _): &Self::Options) -> Result<Waited, Box<dyn std::error::Error>> {
        let run = crate::client::get_run(id)?;
        let mut options = options.clone();
        if run.pr.is_some()
            && let (Some(worktree), Some(branch)) = (&run.worktree, &run.branch)
        {
            options.pushed_head = pushed_head(std::path::Path::new(worktree), branch);
        }
        Ok(wait(
            &run,
            &options,
            &crate::pr::host::real_hosts(),
            &crate::git::RealGit,
            &crate::client::ServerApi,
            &RealClock(Instant::now()),
            &mut |text| eprintln!("{text}"),
        )?)
    }

    fn render(
        &(_, _, json): &Self::Options,
        waited: Waited,
    ) -> Result<crate::cli::Output, Box<dyn std::error::Error>> {
        let exit_code = waited.exit_code;
        Ok(
            crate::cli::Output::json_or_text(json, &waited, || render(&waited))?
                .with_exit_code(exit_code),
        )
    }
}

#[cfg(test)]
mod tests;
