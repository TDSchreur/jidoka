//! `jidoka pr open`: pushes a run's branch and opens its pull request, or finds the one that is open and
//! replaces its description.

use crate::{
    git::{Git, first_line, is_ancestor, valid_branch_name},
    pr::host::{
        Host, NewPr, OpenPr, Origin, PrHost, ToolProblem, check_origin, detect_host, push_problem,
    },
    pr::state::PrState,
    pr::workspace::{PrReport, PrRun, RunReporter, UnansweredComment, Workspace, push_branch},
    run::find::pull_request_key,
    run::inspect::shown,
    run::{MAX_ANSWERS_PER_UPDATE, MAX_TEXT_BYTES, ReviewAnswer},
};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// A title longer than this is rejected, which keeps it a short one-line heading.
const MAX_TITLE_CHARS: usize = 256;
/// A body file larger than this is rejected, so the whole file is never read into memory.
const MAX_BODY_BYTES: u64 = 256 * 1024;

#[derive(Clone, Debug)]
pub(crate) struct Options {
    pub(crate) title: String,
    pub(crate) body_file: PathBuf,
    pub(crate) base: Option<String>,
    pub(crate) json: bool,
}

/// `--title <title> --body-file <path> [--base <branch>] [--json]`, each at most once.
pub(crate) fn parse_options(options: &[&str]) -> Result<Options, String> {
    let (mut title, mut body, mut base, mut json) = (None, None, None, false);
    let mut args = options.iter();
    while let Some(arg) = args.next() {
        let mut value = |flag: &str| {
            args.next()
                .copied()
                .ok_or_else(|| format!("{flag} needs a value."))
        };
        match *arg {
            "--json" if !json => json = true,
            "--title" if title.is_none() => title = Some(value("--title")?.to_string()),
            "--body-file" if body.is_none() => body = Some(value("--body-file")?.to_string()),
            "--base" if base.is_none() => {
                let name = value("--base")?;
                if !valid_branch_name(name) {
                    return Err(format!("{name:?} is not a usable branch name for --base."));
                }
                base = Some(name.to_string());
            }
            "--json" | "--title" | "--body-file" | "--base" => {
                return Err(format!("{arg} was given twice."));
            }
            other => return Err(format!("Unexpected option {other:?}.")),
        }
    }
    let title = title.ok_or("--title is needed.")?;
    let body = body.ok_or("--body-file is needed.")?;
    if title.trim().is_empty()
        || title.chars().count() > MAX_TITLE_CHARS
        || title.chars().any(char::is_control)
    {
        return Err(format!(
            "The title must be one line of 1 to {MAX_TITLE_CHARS} characters."
        ));
    }
    let metadata = std::fs::metadata(&body)
        .map_err(|error| format!("The body file {body:?} cannot be read: {error}."))?;
    if !metadata.is_file() || metadata.len() > MAX_BODY_BYTES {
        return Err(format!(
            "The body file {body:?} must be a file of at most {} KiB.",
            MAX_BODY_BYTES / 1024
        ));
    }
    let body_file = std::fs::canonicalize(&body)
        .map_err(|error| format!("The body file {body:?} cannot be read: {error}."))?;
    Ok(Options {
        title,
        body_file,
        base,
        json,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Opened {
    pub(crate) pull_request: String,
    /// Whether this call opened it; `false` when it was open already and its description was replaced.
    pub(crate) created: bool,
    /// Whether the open pull request kept its description, as on Forgejo, where it is not refreshed (ADR-0055).
    pub(crate) description_kept: bool,
    pub(crate) branch: String,
    pub(crate) base: String,
    /// The commit that was pushed.
    pub(crate) commit: String,
    /// Whether the run now records the pull request; `false` for a run that is not running.
    pub(crate) recorded: bool,
    /// The review comments of fixed Findings this call answered or failed to answer, after the push.
    pub(crate) review_replies: Vec<ReviewReply>,
    /// Review comments of fixed Findings left for the next `pr open`, which answers at most
    /// `MAX_ANSWERS_PER_UPDATE` per call so every posted reply is recorded.
    pub(crate) review_replies_waiting: usize,
}

/// What answering one Finding's review comment came to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ReviewReply {
    /// The Finding, such as `F3`.
    pub(crate) finding: String,
    /// The link to the review comment.
    pub(crate) review_comment: String,
    /// Whether the reply is posted, by this call or an earlier one.
    pub(crate) replied: bool,
    /// Whether the comment is replied to and resolved.
    pub(crate) answered: bool,
    /// Why it was not answered.
    pub(crate) error: Option<String>,
}

/// Pushes the run's branch and opens its pull request, or updates the open one, and records it on the run.
///
/// An open pull request gets the new description (the title stays). After the push the review comments of fixed
/// Findings are answered. A run that records a pull request only updates that one, and stops before pushing when it
/// is no longer open or does not come from origin's repository; one that merged during a Rework counts as not
/// recorded, so a follow-up pull request replaces it.
/// Nothing is pushed unless the checks pass and the host can see the repository. It never forces a push.
pub(crate) fn open(
    run: &PrRun,
    options: &Options,
    host: &dyn PrHost,
    git: &dyn Git,
    reporter: &dyn RunReporter,
) -> Result<Opened, ToolProblem> {
    let Workspace { dir, branch, base } = Workspace::verify(run, options.base.as_deref(), git)?;
    let dir = dir.as_path();
    let read = |args: &[&str]| git.git(dir, args).ok();
    let origin = detect_host(&read)?;
    check_origin(&origin, &read)?;

    let ahead = git
        .git(
            dir,
            &["rev-list", "--count", &format!("refs/remotes/origin/{base}..HEAD")],
        )
        .map_err(|_| {
            ToolProblem(format!(
                "origin/{} is not known in this repository. Run `git fetch origin {}` and try again.",
                shown(&base),
                shown(&base)
            ))
        })?;
    if ahead == "0" {
        return Err(ToolProblem(format!(
            "{} has no commits beyond origin/{}, so there is nothing to open a pull request for.",
            shown(&branch),
            shown(&base)
        )));
    }
    let commit = git.git(dir, &["rev-parse", "HEAD"]).map_err(|error| {
        ToolProblem(format!(
            "HEAD could not be read: {}",
            shown(first_line(&error))
        ))
    })?;

    // Look for the pull request before pushing: it also shows whether the host's tool is signed in.
    let existing = host.find_open(dir, &origin, &branch)?;
    // A recorded pull request that merged during a Rework is over: the follow-up gets a pull request of its own.
    let recorded = run.pr.as_deref().filter(|_| !run.pr_merged_early);
    let existing = match recorded {
        Some(recorded) => Some(recorded_open(
            run, host, &origin, recorded, &branch, existing,
        )?),
        None => existing,
    };
    let new = NewPr {
        branch: &branch,
        base: &base,
        title: &options.title,
        body_file: &options.body_file,
    };
    match existing {
        Some(_) => host.check_body(&origin, &options.body_file)?,
        None => host.check_new(&origin, &new)?,
    }
    push_branch(git, dir, &branch).map_err(|error| push_problem(&origin, &branch, &error))?;

    let (found, created) = match existing {
        Some(found) => (found, false),
        None => match host.create(dir, &origin, &new) {
            Ok(url) => (OpenPr { url, base: None }, true),
            // Someone may have opened it between the look and now: use theirs.
            Err(problem) => match host.find_open(dir, &origin, &branch) {
                Ok(Some(found)) => (found, false),
                _ => return Err(problem),
            },
        },
    };
    // Forgejo leaves the description of an open pull request as it is (ADR-0055); the note says so.
    let description_kept = !created && matches!(origin.host, Host::Forgejo(_));
    if !created && !description_kept {
        // An open pull request gets this description, so a pass after a Rework updates the one reviewers know.
        host.update_body(&origin, &found.url, &options.body_file)
            .map_err(|problem| {
                ToolProblem(format!(
                    "The branch is pushed to the pull request at {}, but its description could not be replaced: {} Run the command again.",
                    shown(&found.url),
                    problem.0
                ))
            })?;
    }
    let (review_replies, review_replies_waiting) =
        answer_review_comments(run, host, git, dir, &commit);
    finish(
        run,
        reporter,
        Opened {
            pull_request: found.url,
            created,
            description_kept,
            branch,
            base: found.base.unwrap_or(base),
            commit,
            recorded: run.running(),
            review_replies,
            review_replies_waiting,
        },
    )
}

/// Answers the review comment of each fixed Finding whose fix commit is in the pushed `head`.
///
/// A failure is kept as that Finding's outcome and never stops the others. Only a running run's comments are
/// answered, since only it records the answers and an answer that is not recorded would be given again on the next
/// `pr open`; for another run each such comment is reported as not answered, with why. For the same reason at most
/// `MAX_ANSWERS_PER_UPDATE` comments are answered, the number one update records; it also returns how many wait.
fn answer_review_comments(
    run: &PrRun,
    host: &dyn PrHost,
    git: &dyn Git,
    dir: &Path,
    head: &str,
) -> (Vec<ReviewReply>, usize) {
    let fixed = run
        .unanswered
        .iter()
        .filter(|comment| is_ancestor(git, dir, &comment.fix_commit, head));
    if !run.running() {
        let why = not_running(run);
        let replies = fixed
            .map(|comment| ReviewReply {
                finding: comment.finding.clone(),
                review_comment: comment.url.clone(),
                replied: comment.replied,
                answered: false,
                error: Some(why.clone()),
            })
            .collect();
        return (replies, 0);
    }
    let fixed: Vec<&UnansweredComment> = fixed.collect();
    let waiting = fixed.len().saturating_sub(MAX_ANSWERS_PER_UPDATE);
    let replies = fixed
        .into_iter()
        .take(MAX_ANSWERS_PER_UPDATE)
        .map(|comment| answer(host, comment))
        .collect();
    (replies, waiting)
}

/// Why a run that is not running answers no review comment, and what the user can do instead.
///
/// A blocked run is resumed and `pr open` run again; a done run cannot be resumed, so the user answers by hand.
fn not_running(run: &PrRun) -> String {
    let advice = match run.status.as_str() {
        "done" => {
            "A done run cannot be resumed, so reply to the comment and resolve it on the pull request yourself."
        }
        _ => "Resume it and run `jidoka pr open` again.",
    };
    format!(
        "run {} is {}, and only a running run records the answer. {advice}",
        shown(&run.id),
        shown(&run.status)
    )
}

/// Replies to one review comment, unless an earlier `pr open` did, then resolves it.
fn answer(host: &dyn PrHost, comment: &UnansweredComment) -> ReviewReply {
    let reply = if comment.replied {
        Ok(())
    } else {
        host.reply_to_review_comment(&comment.url, &reply_to(comment))
    };
    let replied = reply.is_ok();
    let error = reply
        .and_then(|()| host.resolve_review_comment(&comment.url))
        .err()
        .map(|problem| cut(&problem.0, MAX_TEXT_BYTES));
    ReviewReply {
        finding: comment.finding.clone(),
        review_comment: comment.url.clone(),
        replied,
        answered: error.is_none(),
        error,
    }
}

/// The one-line answer to a fixed Finding's review comment: `Fixed in <short sha>: <Finding text>`.
///
/// The Finding's text can repeat a review comment, which anyone may write, so it is a code span: mentions, links
/// and bot commands in it do nothing.
fn reply_to(comment: &UnansweredComment) -> String {
    let short: String = comment.fix_commit.chars().take(7).collect();
    let text = comment
        .text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    format!("Fixed in {short}: {}", code_span(&text))
}

/// `text` as one Markdown code span, fenced by more backticks than it holds in a row.
///
/// A text that starts or ends with a backtick is padded with a space, which Markdown strips again.
fn code_span(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// `text` cut to at most `limit` bytes, at a character boundary.
fn cut(text: &str, limit: usize) -> String {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// The pull request the run records, with its base, when it is still open from `branch` in origin's repository,
/// where the branch is pushed. `listed` is the open pull request the host listed for the branch; another one is
/// never used, so a run never updates someone else's pull request.
///
/// # Errors
///
/// Returns a problem, before anything is pushed, when the recorded pull request is no longer open, comes from
/// another repository (a fork) or another branch, or cannot be read.
fn recorded_open(
    run: &PrRun,
    host: &dyn PrHost,
    origin: &Origin,
    recorded: &str,
    branch: &str,
    listed: Option<OpenPr>,
) -> Result<OpenPr, ToolProblem> {
    let wanted = pull_request_key(recorded);
    if let Some(found) = listed.filter(|found| pull_request_key(&found.url) == wanted) {
        return Ok(found);
    }
    // The host listed another pull request or none: ask about the recorded one itself.
    let found = host.recorded(origin, recorded)?;
    let open = matches!(found.state, PrState::Open | PrState::Draft);
    if open && found.from_origin && found.branch == branch {
        return Ok(OpenPr {
            url: recorded.to_string(),
            base: Some(found.base),
        });
    }
    let why = if !open {
        format!("is {}", found.state.label())
    } else if !found.from_origin {
        "comes from another repository than origin, where the branch is pushed".to_string()
    } else {
        format!(
            "comes from {} instead of {}",
            shown(&found.branch),
            shown(branch)
        )
    };
    Err(ToolProblem(format!(
        "Run {} records the pull request at {}, but it {why}, so nothing was pushed. Reopen it, or record the pull request to update with `jidoka run update {} --pr <url>` (`--clear-pr` lets `pr open` open a new one).",
        shown(&run.id),
        shown(recorded),
        shown(&run.id)
    )))
}

/// Records the pull request and the review answers on a running run and returns the result.
fn finish(run: &PrRun, reporter: &dyn RunReporter, opened: Opened) -> Result<Opened, ToolProblem> {
    if run.running() {
        let report = PrReport::Opened {
            pull_request: opened.pull_request.clone(),
            answers: opened
                .review_replies
                .iter()
                .map(|reply| ReviewAnswer {
                    id: reply.finding.clone(),
                    replied: reply.replied,
                    error: reply.error.clone(),
                })
                .collect(),
        };
        reporter.report(&run.id, &report).map_err(|error| {
            ToolProblem(format!(
                "The pull request is open at {}, but the run could not be updated: {error}. Run the command again; it finds the pull request and records it.",
                shown(&opened.pull_request)
            ))
        })?;
    }
    Ok(opened)
}

/// The result as text.
pub(crate) fn render(opened: &Opened, run: &PrRun) -> String {
    let mut text = format!(
        "{}: {}\n  Branch: {}\n  Base: {}\n  Pushed commit: {}\n",
        if opened.created {
            "Pull request opened"
        } else if opened.description_kept {
            "Pull request already open, branch pushed"
        } else {
            "Pull request already open, description updated"
        },
        shown(&opened.pull_request),
        shown(&opened.branch),
        shown(&opened.base),
        shown(&opened.commit.chars().take(7).collect::<String>())
    );
    if !opened.recorded {
        text.push_str(&format!(
            "  Run status is {}. Record the pull request with `jidoka run update {} --pr {}`.\n",
            shown(&run.status),
            shown(&run.id),
            shown(&opened.pull_request)
        ));
    }
    for reply in opened.review_replies.iter().filter(|reply| reply.answered) {
        text.push_str(&format!(
            "  Answered the review comment of {}: {}\n",
            shown(&reply.finding),
            shown(&reply.review_comment)
        ));
    }
    text
}

/// One warning line for each review comment that could not be answered, and one for those left for later, after
/// a note when the description of an open pull request was kept.
fn warnings(opened: &Opened) -> String {
    let mut text = String::new();
    if opened.description_kept {
        text.push_str("Note: Forgejo pull request descriptions are not refreshed (ADR-0055); the pull request keeps its description. Edit it on the server if it should change.\n");
    }
    text.extend(opened.review_replies.iter().filter_map(|reply| {
        let error = reply.error.as_deref()?;
        Some(format!(
            "Warning: the review comment of {} ({}) was not answered: {} Run `jidoka pr open` again to retry.\n",
            shown(&reply.finding),
            shown(&reply.review_comment),
            shown(error)
        ))
    }));
    if opened.review_replies_waiting > 0 {
        text.push_str(&format!(
            "Warning: {} more fixed review comments were not answered, since one `jidoka pr open` answers at most {MAX_ANSWERS_PER_UPDATE}. Run `jidoka pr open` again to answer them.\n",
            opened.review_replies_waiting
        ));
    }
    text
}

/// `jidoka pr open <run-id> --title <title> --body-file <path>`: opens the run's pull request.
///
/// It pushes the run's branch, opens the pull request or replaces the description of the one that is open, and
/// records it on the run.
pub(crate) struct OpenCommand;

impl crate::cli::Command for OpenCommand {
    type Options = (String, Options);
    /// The pull request, and the run it belongs to.
    type Outcome = (Opened, PrRun);

    fn parse(words: &[&str]) -> Result<Self::Options, Box<dyn std::error::Error>> {
        let (id, options) = crate::cli::split_first(words);
        let parsed = parse_options(options).map_err(crate::cli::usage_error)?;
        crate::client::check_run_id(id)?;
        Ok((id.to_owned(), parsed))
    }

    fn run((id, parsed): &Self::Options) -> Result<Self::Outcome, Box<dyn std::error::Error>> {
        let run = crate::client::get_run(id)?;
        let info = PrRun::from_run(id, &run);
        let opened = open(
            &info,
            parsed,
            &crate::pr::host::real_hosts(),
            &crate::git::RealGit,
            &crate::client::ServerApi,
        )
        .map_err(|problem| shown(&problem.0))?;
        Ok((opened, info))
    }

    fn render(
        (_, parsed): &Self::Options,
        (opened, info): Self::Outcome,
    ) -> Result<crate::cli::Output, Box<dyn std::error::Error>> {
        let mut output =
            crate::cli::Output::json_or_text(parsed.json, &opened, || render(&opened, &info))?;
        output.stderr = warnings(&opened);
        Ok(output)
    }
}

#[cfg(test)]
mod tests;
