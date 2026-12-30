//! The GitHub adapter: reads pull requests on GitHub and GitHub Enterprise with `gh`.

use super::{
    Adapter, Head, MAX_LOGS, NewPr, OpenPr, Origin, RecordedPr, ToolError, ToolOutput, ToolProblem,
    Tools, encode_segment, excerpt, unsupported, watch::Snapshot,
};
use crate::{
    git::first_line,
    pr::state::PrState,
    pr::wait::{BaseResult, BaseState, CheckResult, Failure},
    run::Comment,
    run::inspect::shown,
};
use std::path::Path;

/// The fields of a pull request a watch reads.
const WATCH_FIELDS: &str = "state,isDraft,headRefOid,mergeStateStatus";
pub(super) struct GitHub;

impl Adapter for GitHub {
    fn state(&self, tools: &dyn Tools, url: &str) -> Result<PrState, ToolProblem> {
        state_of(&view(tools, url, "state,isDraft")?)
    }

    fn head(&self, tools: &dyn Tools, url: &str) -> Result<Head, ToolProblem> {
        let data = view(tools, url, "state,isDraft,headRefOid,headRefName")?;
        let text = |field: &str| data[field].as_str().unwrap_or("").to_string();
        Ok(Head {
            state: state_of(&data)?,
            commit: text("headRefOid"),
            branch: text("headRefName"),
        })
    }

    /// It comes from origin's repository when its head repository has origin's owner and name. The host is
    /// not compared, so an origin reached through an SSH host alias still matches.
    fn recorded(
        &self,
        tools: &dyn Tools,
        origin: &Origin,
        url: &str,
    ) -> Result<RecordedPr, ToolProblem> {
        let data = view(
            tools,
            url,
            "state,isDraft,headRefName,baseRefName,headRepository,headRepositoryOwner",
        )?;
        let text = |field: &str| data[field].as_str().unwrap_or("").to_string();
        let head = (
            data["headRepositoryOwner"]["login"].as_str(),
            data["headRepository"]["name"].as_str(),
        );
        let from_origin = match (remote_owner_repo(&origin.url), head) {
            (Some((owner, repo)), (Some(head_owner), Some(head_repo))) => {
                owner.eq_ignore_ascii_case(head_owner) && repo.eq_ignore_ascii_case(head_repo)
            }
            _ => false,
        };
        Ok(RecordedPr {
            state: state_of(&data)?,
            branch: text("headRefName"),
            base: text("baseRefName"),
            from_origin,
        })
    }

    fn snapshot(&self, tools: &dyn Tools, url: &str) -> Result<Snapshot, ToolProblem> {
        let before = view(tools, url, WATCH_FIELDS)?;
        let state = state_of(&before)?;
        let (checks, after) = if matches!(state, PrState::Open | PrState::Draft) {
            // The pull request is read again after its checks, so the checks belong to the head it reports.
            (read_checks(tools, url)?, view(tools, url, WATCH_FIELDS)?)
        } else if state == PrState::Merged {
            // The checks of a merged pull request are best effort: it is merged either way.
            (read_checks(tools, url).unwrap_or_default(), before)
        } else {
            (Vec::new(), before)
        };
        let base = match after["mergeStateStatus"].as_str().unwrap_or("") {
            "BEHIND" => Some(BaseState::Behind),
            "DIRTY" => Some(BaseState::Conflicts),
            // GitHub has not worked it out yet.
            "UNKNOWN" | "" => None,
            _ => Some(BaseState::UpToDate),
        };
        Ok(Snapshot {
            state: state_of(&after)?,
            head: after["headRefOid"].as_str().unwrap_or("").to_string(),
            applies: !checks.is_empty(),
            checks,
            base,
        })
    }

    /// The failed checks, each Actions run's log fetched once (the first failed check of a run carries it),
    /// for at most `MAX_LOGS` runs. A log that cannot be fetched leaves the name and link only.
    /// The base branch is looked at once, and only when a check failed.
    fn failures(&self, tools: &dyn Tools, url: &str, checks: &[CheckResult]) -> Vec<Failure> {
        let mut fetched: Vec<&str> = Vec::new();
        let mut out = Vec::new();
        let base = base_results(tools, url);
        for check in checks.iter().filter(|check| check.bucket == "fail") {
            let mut text = None;
            if let Some((id, repository)) = run_of_link(&check.link)
                && !fetched.contains(&id)
                && fetched.len() < MAX_LOGS
            {
                fetched.push(id);
                text = tools
                    .gh(
                        None,
                        &["run", "view", id, "--repo", &repository, "--log-failed"],
                    )
                    .ok()
                    .filter(|output| output.code == Some(0))
                    .and_then(|output| excerpt(&output.stdout));
            }
            out.push(Failure {
                name: check.name.clone(),
                link: check.link.clone(),
                base_result: base_result_of(&base, &check.name),
                excerpt: text,
            });
        }
        out
    }

    fn find_open(
        &self,
        tools: &dyn Tools,
        dir: &Path,
        _origin: &Origin,
        branch: &str,
    ) -> Result<Option<OpenPr>, ToolProblem> {
        find_open(tools, dir, branch)
    }

    fn create(
        &self,
        tools: &dyn Tools,
        dir: &Path,
        _origin: &Origin,
        pr: &NewPr,
    ) -> Result<String, ToolProblem> {
        create(tools, dir, pr)
    }

    fn update_body(
        &self,
        tools: &dyn Tools,
        url: &str,
        body_file: &Path,
    ) -> Result<(), ToolProblem> {
        update_body(tools, url, body_file)
    }

    /// Replies in the review thread of a thread comment, or with a linking comment to any other comment.
    ///
    /// A conversation comment or a review body has no thread, so it gets a pull request comment that links it.
    fn reply(
        &self,
        tools: &dyn Tools,
        pull_request: &str,
        comment: &Comment,
        reply: &str,
    ) -> Result<(), ToolProblem> {
        let place = PrPlace::of(pull_request)?;
        let link = match *comment {
            Comment::GitHubThread(id) => {
                let thread = review_thread(tools, &place, id)?;
                return reply_in_thread(tools, &place, &thread, reply);
            }
            Comment::GitHubConversation(id) => format!("{pull_request}#issuecomment-{id}"),
            Comment::GitHubReview(id) => format!("{pull_request}#pullrequestreview-{id}"),
            Comment::AzureThread { .. } => return Err(unsupported()),
        };
        let path = format!(
            "repos/{}/{}/issues/{}/comments",
            place.owner, place.repo, place.number
        );
        let body = format!("body={reply} (in reply to {link})");
        api(
            tools,
            &place.host,
            &["--method", "POST", &path, "-f", &body],
        )
        .map(drop)
    }

    /// A review thread is resolved; a conversation comment or a review body cannot be, so GitHub is not asked.
    fn resolve(
        &self,
        tools: &dyn Tools,
        pull_request: &str,
        comment: &Comment,
    ) -> Result<(), ToolProblem> {
        let place = PrPlace::of(pull_request)?;
        match *comment {
            Comment::GitHubThread(id) => {
                let thread = review_thread(tools, &place, id)?;
                resolve_thread(tools, &place, &thread)
            }
            Comment::GitHubConversation(_) | Comment::GitHubReview(_) => Ok(()),
            Comment::AzureThread { .. } => Err(unsupported()),
        }
    }
}

/// The GitHub pull request a link points to, as GitHub's API names it.
struct PrPlace {
    host: String,
    owner: String,
    repo: String,
    number: String,
}

impl PrPlace {
    fn of(url: &str) -> Result<Self, ToolProblem> {
        let pull_request = pull_request(url).ok_or_else(unsupported)?;
        pull_request
            .strip_prefix("https://")
            .or_else(|| pull_request.strip_prefix("http://"))
            .and_then(|rest| rest.rsplit_once("/pull/"))
            .and_then(|(place, number)| {
                repo_place(place).map(|(host, owner, repo)| Self {
                    host: host.into(),
                    owner: owner.into(),
                    repo: repo.into(),
                    number: number.into(),
                })
            })
            .ok_or_else(unsupported)
    }
}

/// Pages of review threads read before giving up, so a misbehaving response cannot loop forever.
const MAX_THREAD_PAGES: usize = 20;

/// The review threads of a pull request with the ids of their comments.
///
/// It reads one page of 100 threads after `$cursor`, and the first 100 comments of each.
const THREADS_QUERY: &str = "query($owner: String!, $repo: String!, $number: Int!, $cursor: String) { repository(owner: $owner, name: $repo) { pullRequest(number: $number) { reviewThreads(first: 100, after: $cursor) { pageInfo { hasNextPage endCursor } nodes { id comments(first: 100) { nodes { databaseId } } } } } } }";
const REPLY_MUTATION: &str = "mutation($thread: ID!, $body: String!) { addPullRequestReviewThreadReply(input: {pullRequestReviewThreadId: $thread, body: $body}) { comment { id } } }";
const RESOLVE_MUTATION: &str = "mutation($thread: ID!) { resolveReviewThread(input: {threadId: $thread}) { thread { isResolved } } }";

/// The GraphQL id of the review thread that holds comment `comment` (its REST id).
fn review_thread(tools: &dyn Tools, place: &PrPlace, comment: u64) -> Result<String, ToolProblem> {
    let query = format!("query={THREADS_QUERY}");
    let owner = format!("owner={}", place.owner);
    let repo = format!("repo={}", place.repo);
    let number = format!("number={}", place.number);
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_THREAD_PAGES {
        let after = cursor.as_ref().map(|cursor| format!("cursor={cursor}"));
        let mut args = vec![
            "graphql", "-f", &query, "-f", &owner, "-f", &repo, "-F", &number,
        ];
        if let Some(after) = &after {
            args.extend(["-f", after.as_str()]);
        }
        let data = api(tools, &place.host, &args)?;
        let threads = &data["data"]["repository"]["pullRequest"]["reviewThreads"];
        for thread in threads["nodes"].as_array().into_iter().flatten() {
            let holds = thread["comments"]["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|known| known["databaseId"].as_u64() == Some(comment));
            if holds && let Some(id) = thread["id"].as_str() {
                return Ok(id.to_string());
            }
        }
        cursor = threads["pageInfo"]["endCursor"]
            .as_str()
            .filter(|_| threads["pageInfo"]["hasNextPage"].as_bool() == Some(true))
            .map(str::to_string);
        if cursor.is_none() {
            break;
        }
    }
    Err(ToolProblem(format!(
        "GitHub lists no review thread with comment {comment} on the pull request."
    )))
}

/// Replies `reply` in review thread `thread`.
fn reply_in_thread(
    tools: &dyn Tools,
    place: &PrPlace,
    thread: &str,
    reply: &str,
) -> Result<(), ToolProblem> {
    let thread = format!("thread={thread}");
    let body = format!("body={reply}");
    let query = format!("query={REPLY_MUTATION}");
    let replied = api(
        tools,
        &place.host,
        &["graphql", "-f", &query, "-f", &thread, "-f", &body],
    )?;
    if replied["data"]["addPullRequestReviewThreadReply"]["comment"]["id"].is_null() {
        return Err(ToolProblem(
            "GitHub did not confirm the reply in the review thread.".into(),
        ));
    }
    Ok(())
}

/// Resolves review thread `thread`.
fn resolve_thread(tools: &dyn Tools, place: &PrPlace, thread: &str) -> Result<(), ToolProblem> {
    let thread = format!("thread={thread}");
    let query = format!("query={RESOLVE_MUTATION}");
    let resolved = api(
        tools,
        &place.host,
        &["graphql", "-f", &query, "-f", &thread],
    )?;
    if resolved["data"]["resolveReviewThread"]["thread"]["isResolved"].as_bool() != Some(true) {
        return Err(ToolProblem(
            "The reply is in the review thread, but GitHub did not confirm that the thread is resolved."
                .into(),
        ));
    }
    Ok(())
}

/// `gh api --hostname <host> <args>`, parsed. The host is always named, github.com too, so a `GH_HOST` for
/// another host cannot redirect the call. `-f` fields are sent as they are, so a reply is never read as a file.
fn api(tools: &dyn Tools, host: &str, args: &[&str]) -> Result<serde_json::Value, ToolProblem> {
    let mut all = vec!["api", "--hostname", host];
    all.extend_from_slice(args);
    let output = run_gh(tools, None, &all)?;
    if output.code != Some(0) {
        return Err(problem("api", &output));
    }
    serde_json::from_str(&output.stdout)
        .map_err(|error| ToolProblem(format!("`gh api` gave output that is not JSON: {error}")))
}

/// The checks of the pull request at `url`, from `gh pr checks`.
fn read_checks(tools: &dyn Tools, url: &str) -> Result<Vec<CheckResult>, ToolProblem> {
    let pull_request = pull_request(url).ok_or_else(unsupported)?;
    let args = [
        "pr",
        "checks",
        pull_request.as_str(),
        "--json",
        "name,bucket,state,link",
    ];
    let output = run_gh(tools, None, &args)?;
    // `gh pr checks` exits non-zero while checks are pending or failed; the JSON is what counts.
    let stdout = output.stdout.trim();
    if !stdout.starts_with('[') {
        if output.stderr.to_lowercase().contains("no checks reported") {
            return Ok(Vec::new());
        }
        return Err(problem("pr checks", &output));
    }
    let items: Vec<serde_json::Value> = serde_json::from_str(stdout).map_err(|error| {
        ToolProblem(format!(
            "`gh pr checks` gave output that is not JSON: {error}"
        ))
    })?;
    Ok(items
        .iter()
        .map(|item| {
            let text = |name: &str| item[name].as_str().unwrap_or("").to_string();
            CheckResult {
                name: text("name"),
                bucket: text("bucket"),
                link: text("link"),
            }
        })
        .collect())
}

/// The run id and the repository of a check link such as `https://github.com/o/r/actions/runs/123/job/4`.
/// The repository is written as `gh --repo` takes it: `owner/repo`, or `host/owner/repo` away from github.com.
fn run_of_link(link: &str) -> Option<(&str, String)> {
    let rest = link
        .strip_prefix("https://")
        .or_else(|| link.strip_prefix("http://"))?;
    let (place, tail) = rest.split_once("/actions/runs/")?;
    let id = tail.split(['/', '?', '#']).next()?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (host, owner, repo) = repo_place(place)?;
    let repository = if host == "github.com" {
        format!("{owner}/{repo}")
    } else {
        format!("{host}/{owner}/{repo}")
    };
    Some((id, repository))
}

/// The host, owner and repository of `host/owner/repo`, when each part is safe to hand to `gh` as part of
/// an argument.
fn repo_place(place: &str) -> Option<(&str, &str, &str)> {
    let name_ok = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-:".contains(c))
    };
    // The host and the owner start the `--repo` value, so they must not look like an option; a repository
    // may start with a dot (`.github`), but `.` and `..` are paths.
    let starts_plain = |part: &str| {
        part.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
    };
    let parts: Vec<&str> = place.split('/').collect();
    let [host, owner, repo] = parts[..] else {
        return None;
    };
    if !(name_ok(host) && starts_plain(host) && name_ok(owner) && starts_plain(owner))
        || !name_ok(repo)
        || matches!(repo, "." | "..")
    {
        return None;
    }
    Some((host, owner, repo))
}

/// How many check runs and commit statuses of the base branch are read, one page of each.
///
/// A base branch with more checks than this is truncated, and the checks beyond it give `Unknown`.
const BASE_PAGE_SIZE: usize = 100;

/// What the base branch's head commit checks and statuses say, by name.
///
/// `None` when neither could be read. At most [`BASE_PAGE_SIZE`] of each are read.
fn base_results(tools: &dyn Tools, url: &str) -> Option<Vec<(String, BaseResult)>> {
    let pull_request = pull_request(url)?;
    let rest = pull_request
        .strip_prefix("https://")
        .or_else(|| pull_request.strip_prefix("http://"))?;
    let (host, owner, repo) = repo_place(rest.split_once("/pull/")?.0)?;
    let base = view(tools, url, "baseRefName").ok()?;
    let base = base["baseRefName"]
        .as_str()
        .filter(|name| !name.is_empty())?;
    let commit = base
        .split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/");
    let api = |what: &str| {
        let path =
            format!("repos/{owner}/{repo}/commits/{commit}/{what}?per_page={BASE_PAGE_SIZE}");
        let mut args = vec!["api"];
        if host != "github.com" {
            args.extend(["--hostname", host]);
        }
        args.push(&path);
        let output = run_gh(tools, None, &args).ok()?;
        (output.code == Some(0))
            .then(|| serde_json::from_str::<serde_json::Value>(&output.stdout).ok())
            .flatten()
    };
    let runs = api("check-runs");
    let statuses = api("status");
    if runs.is_none() && statuses.is_none() {
        return None;
    }
    let mut results = Vec::new();
    for item in runs
        .iter()
        .filter_map(|runs| runs["check_runs"].as_array())
        .flatten()
    {
        let result = match item["conclusion"].as_str() {
            Some("failure" | "timed_out" | "startup_failure") => BaseResult::Failing,
            Some("success" | "neutral") => BaseResult::Passing,
            _ => BaseResult::Unknown,
        };
        results.push((item["name"].as_str().unwrap_or("").to_string(), result));
    }
    for item in statuses
        .iter()
        .filter_map(|status| status["statuses"].as_array())
        .flatten()
    {
        let result = match item["state"].as_str() {
            Some("failure" | "error") => BaseResult::Failing,
            Some("success") => BaseResult::Passing,
            _ => BaseResult::Unknown,
        };
        results.push((item["context"].as_str().unwrap_or("").to_string(), result));
    }
    Some(results)
}

/// The result of the check called `name` on the base branch.
///
/// `Unknown` without a match or when the matches disagree.
fn base_result_of(base: &Option<Vec<(String, BaseResult)>>, name: &str) -> BaseResult {
    let mut found = base
        .iter()
        .flatten()
        .filter(|(base_name, _)| base_name == name)
        .map(|(_, result)| *result);
    match found.next() {
        Some(first) if found.all(|result| result == first) => first,
        _ => BaseResult::Unknown,
    }
}

fn state_of(data: &serde_json::Value) -> Result<PrState, ToolProblem> {
    match (data["state"].as_str(), data["isDraft"].as_bool()) {
        (Some("OPEN"), Some(true)) => Ok(PrState::Draft),
        (Some("OPEN"), _) => Ok(PrState::Open),
        (Some("MERGED"), _) => Ok(PrState::Merged),
        (Some("CLOSED"), _) => Ok(PrState::Closed),
        (other, _) => Err(ToolProblem(format!(
            "GitHub reported an unknown pull request state: {}",
            other.unwrap_or("none")
        ))),
    }
}

/// `gh pr view <pull request> --json <fields>`, parsed.
fn view(tools: &dyn Tools, url: &str, fields: &str) -> Result<serde_json::Value, ToolProblem> {
    let pull_request = pull_request(url).ok_or_else(unsupported)?;
    let output = run_gh(
        tools,
        None,
        &["pr", "view", &pull_request, "--json", fields],
    )?;
    if output.code != Some(0) {
        return Err(problem("pr view", &output));
    }
    serde_json::from_str(&output.stdout).map_err(|error| {
        ToolProblem(format!(
            "`gh pr view` gave output that is not JSON: {error}"
        ))
    })
}

/// The first open pull request of `branch` in the repository of `dir`.
///
/// `gh pr list --head` matches by branch name only, so a pull request from a fork that happens to use the
/// same name is skipped.
fn find_open(tools: &dyn Tools, dir: &Path, branch: &str) -> Result<Option<OpenPr>, ToolProblem> {
    let args = [
        "pr",
        "list",
        "--head",
        branch,
        "--state",
        "open",
        "--json",
        "url,baseRefName,isCrossRepository",
    ];
    let output = run_gh(tools, Some(dir), &args)?;
    if output.code != Some(0) {
        return Err(problem("pr list", &output));
    }
    let list: Vec<serde_json::Value> =
        serde_json::from_str(output.stdout.trim()).map_err(|error| {
            ToolProblem(format!(
                "`gh pr list` gave output that is not JSON: {error}"
            ))
        })?;
    let Some(item) = list
        .iter()
        .find(|item| item["isCrossRepository"].as_bool() != Some(true))
    else {
        return Ok(None);
    };
    let url = item["url"].as_str().ok_or_else(|| {
        ToolProblem(
            "`gh pr list` gave an open pull request without a URL, so it was not reused.".into(),
        )
    })?;
    Ok(Some(OpenPr {
        url: url.to_string(),
        base: item["baseRefName"]
            .as_str()
            .filter(|base| !base.is_empty())
            .map(str::to_string),
    }))
}

/// Opens `pr` with `gh pr create` in the repository of `dir` and returns its URL.
fn create(tools: &dyn Tools, dir: &Path, pr: &NewPr) -> Result<String, ToolProblem> {
    let body = pr.body_file.display().to_string();
    let output = run_gh(
        tools,
        Some(dir),
        &[
            "pr",
            "create",
            "--base",
            pr.base,
            "--head",
            pr.branch,
            "--title",
            pr.title,
            "--body-file",
            &body,
        ],
    )?;
    if output.code != Some(0) {
        return Err(problem("pr create", &output));
    }
    let url = output
        .stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| line.starts_with("https://") || line.starts_with("http://"))
        .ok_or_else(|| {
            ToolProblem(format!(
                "`gh pr create` did not print the pull request's URL: {}",
                shown(first_line(&output.stdout))
            ))
        })?;
    Ok(url.to_string())
}

/// Replaces the description of the pull request at `url` through GitHub's REST API, as
/// `gh api --method PATCH --hostname <host> repos/<owner>/<repo>/pulls/<number> --field body=@<file>`; the
/// title stays.
///
/// `gh pr edit` is not used: older `gh` releases fail on it whenever GitHub refuses the Projects (classic)
/// fields it asks for (cli/cli#11983). `gh` reads the file itself, so a multi-line body is never an argument.
fn update_body(tools: &dyn Tools, url: &str, body_file: &Path) -> Result<(), ToolProblem> {
    let PrPlace {
        host,
        owner,
        repo,
        number,
    } = PrPlace::of(url)?;
    let path = format!("repos/{owner}/{repo}/pulls/{number}");
    let body = format!("body=@{}", body_file.display());
    // The host is always named, github.com too, so a `GH_HOST` for another host cannot redirect the edit.
    let args = [
        "api",
        "--method",
        "PATCH",
        "--hostname",
        host.as_str(),
        path.as_str(),
        "--field",
        body.as_str(),
    ];
    let output = run_gh(tools, None, &args)?;
    if output.code != Some(0) {
        return Err(problem("api", &output));
    }
    Ok(())
}

/// A github.com repository identified by its origin URL.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct GitHubRepo {
    pub(crate) owner: String,
    pub(crate) repository: String,
}

impl GitHubRepo {
    /// The github.com repository an origin URL names.
    ///
    /// The URL is HTTPS or SSH, with or without `.git`. `None` for a URL of another host or one that does not
    /// name one repository.
    pub(crate) fn from_remote(remote: &str) -> Option<Self> {
        let (owner, repository) = owner_repo(remote_path(remote)?)?;
        Some(Self {
            owner: owner.to_string(),
            repository: repository.to_string(),
        })
    }
}

/// The owner and repository a remote URL of any GitHub host names, in its HTTPS, SSH or scp-like
/// (`git@host:owner/repo`) spelling, with or without `.git`.
pub(crate) fn remote_owner_repo(remote: &str) -> Option<(&str, &str)> {
    owner_repo(split_remote(remote)?.1)
}

/// Splits an HTTPS, HTTP, SSH or scp-like (`git@host:owner/repo`) remote into its host and the path after it.
/// The host is lower case, without user or port.
///
/// `None` for a remote that names no host, such as a local path. Every reader of a remote goes through here,
/// so they all agree on what a remote looks like.
pub(super) fn split_remote(remote: &str) -> Option<(String, &str)> {
    let (authority, path) = match remote
        .strip_prefix("https://")
        .or_else(|| remote.strip_prefix("http://"))
        .or_else(|| remote.strip_prefix("ssh://"))
    {
        Some(rest) => rest.split_once('/')?,
        None => {
            let (authority, path) = remote.split_once(':')?;
            // A single letter is a Windows drive (`C:\repo`), not a host.
            if authority.len() == 1 {
                return None;
            }
            (authority, path)
        }
    };
    // Drop the user (`git@`) and the port (`:22`).
    let host = authority.rsplit('@').next()?.split(':').next()?;
    let valid = !host.is_empty() && !host.contains(['/', '\\']);
    valid.then(|| (host.to_ascii_lowercase(), path))
}

/// The owner and repository of a remote's `owner/repo` path, with or without `.git` or a trailing slash.
pub(super) fn owner_repo(path: &str) -> Option<(&str, &str)> {
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    match path.split('/').collect::<Vec<_>>()[..] {
        [owner, repository] if !owner.is_empty() && !repository.is_empty() => {
            Some((owner, repository))
        }
        _ => None,
    }
}

/// Whether `remote` is a GitHub origin URL in any of its usual spellings: github.com, or a `*.ghe.com` host
/// (GitHub Enterprise Cloud with data residency). A GitHub Enterprise Server host has any name and needs
/// `jidoka.prProvider`.
pub(super) fn is_remote(remote: &str) -> bool {
    remote_path(remote).is_some()
        || remote_host(remote).is_some_and(|host| {
            host.strip_suffix(".ghe.com")
                .is_some_and(|name| !name.is_empty())
        })
}

/// The lower-case host name of a remote, without user or port. `None` for a remote that names no host, such
/// as a local path.
pub(crate) fn remote_host(remote: &str) -> Option<String> {
    Some(split_remote(remote)?.0)
}

/// The repository path of a github.com remote, after the host; `None` for a remote of another host. The user
/// and port in a remote are ignored.
fn remote_path(remote: &str) -> Option<&str> {
    let (host, path) = split_remote(remote)?;
    (host == "github.com").then_some(path)
}

/// The GitHub (or GitHub Enterprise) pull request a link points to, as `<repository>/pull/<number>`: a link to
/// one of its tabs (`/files`) or comments (`#issuecomment-1`) is cut back to the pull request. None for a link
/// that is not a pull request.
pub(super) fn pull_request(url: &str) -> Option<String> {
    let page = url.split(['?', '#']).next().unwrap_or(url);
    // The last /pull/<number>, so a repository that is itself called pull still works.
    page.rmatch_indices("/pull/").find_map(|(at, marker)| {
        let number = page[at + marker.len()..].split('/').next().unwrap_or("");
        (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
            .then(|| format!("{}/pull/{number}", &page[..at]))
    })
}

/// Runs `gh` with `args`, in `dir` when given.
///
/// # Errors
///
/// Returns a problem that says what to do when `gh` cannot be started.
fn run_gh(tools: &dyn Tools, dir: Option<&Path>, args: &[&str]) -> Result<ToolOutput, ToolProblem> {
    started(tools.gh(dir, args))
}

/// What `gh` printed, or a problem that says what to do when it could not be started.
fn started(result: Result<ToolOutput, ToolError>) -> Result<ToolOutput, ToolProblem> {
    result.map_err(|error| match error {
        ToolError::NotInstalled => ToolProblem(
            "The GitHub CLI (`gh`) is not installed or not on PATH. Install it from https://cli.github.com, run `gh auth login`, and try again."
                .into(),
        ),
        ToolError::Other(text) => ToolProblem(format!("Could not run `gh`: {text}")),
    })
}

/// A failed `gh <what>` call as a message that says what to do.
fn problem(what: &str, output: &ToolOutput) -> ToolProblem {
    let stderr = output.stderr.to_lowercase();
    if output.code == Some(4) || stderr.contains("gh auth login") {
        return ToolProblem(
            "The GitHub CLI is not signed in. Run `gh auth login` and try again.".into(),
        );
    }
    let detail = shown(first_line(if output.stderr.trim().is_empty() {
        &output.stdout
    } else {
        &output.stderr
    }));
    if stderr.contains("error connecting")
        || stderr.contains("could not resolve host")
        || stderr.contains("no such host")
        || stderr.contains("i/o timeout")
    {
        return ToolProblem(format!(
            "Could not reach GitHub. Check your network connection and try again. ({detail})"
        ));
    }
    ToolProblem(format!("`gh {what}` failed: {detail}"))
}
