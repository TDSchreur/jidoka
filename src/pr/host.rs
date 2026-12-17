//! Pull request host: reads, opens and watches pull requests on GitHub and Azure Repos, and opens and reads them
//! on Forgejo.
//!
//! GitHub is reached with `gh`, Azure Repos with `az` and Forgejo with `fj` (basic support only, ADR-0055),
//! behind one interface, so callers never ask which host a pull request lives on. It also works out which host
//! a repository uses from its origin remote.

mod azure;
mod forgejo;
mod github;
mod watch;

pub(crate) use azure::AzureRepo;
pub(crate) use forgejo::ForgejoRepo;
pub(crate) use github::{GitHubRepo, remote_host, remote_owner_repo};

use crate::{
    git::last_line,
    pr::state::PrState,
    pr::wait::{BaseResult, CheckResult, Clock, Failure, Options, Waited},
    run::inspect::shown,
    run::{Comment, CommentLink},
};
use std::{io, path::Path, process::Command};

/// A problem with the tools or the pull request, not an outcome. The message says what to do.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ToolProblem(pub(crate) String);

/// What a command line tool printed.
#[derive(Clone, Debug)]
pub(crate) struct ToolOutput {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

/// Why a command line tool could not be started.
#[derive(Debug)]
pub(crate) enum ToolError {
    NotInstalled,
    Other(String),
}

/// Starts the hosts' command line tools. The real implementation starts programs; adapter tests answer
/// from a script.
pub(crate) trait Tools {
    /// Runs `gh` with `args`, in `dir` when given, so that it finds the repository from the git remotes there.
    fn gh(&self, dir: Option<&Path>, args: &[&str]) -> Result<ToolOutput, ToolError>;

    /// Runs the Azure CLI with `args`.
    fn az(&self, args: &[&str]) -> Result<ToolOutput, ToolError>;

    /// Runs forgejo-cli (`fj`) with `args`, in `dir` when given, so that it finds the repository from the git
    /// remotes there.
    fn fj(&self, dir: Option<&Path>, args: &[&str]) -> Result<ToolOutput, ToolError>;

    /// Runs git with `args` in the current directory, for what a host's own tool cannot read, such as a Forgejo
    /// pull request's head commit. Git reaches remotes only over HTTP(S) and ssh, and follows a redirect only on
    /// the first request.
    fn git(&self, args: &[&str]) -> Result<ToolOutput, ToolError>;
}

impl<T: Tools + ?Sized> Tools for &T {
    fn gh(&self, dir: Option<&Path>, args: &[&str]) -> Result<ToolOutput, ToolError> {
        (**self).gh(dir, args)
    }

    fn az(&self, args: &[&str]) -> Result<ToolOutput, ToolError> {
        (**self).az(args)
    }

    fn fj(&self, dir: Option<&Path>, args: &[&str]) -> Result<ToolOutput, ToolError> {
        (**self).fj(dir, args)
    }

    fn git(&self, args: &[&str]) -> Result<ToolOutput, ToolError> {
        (**self).git(args)
    }
}

/// The real `gh`, `az` and `fj`.
pub(crate) struct RealTools;

/// The hosts as the CLI and the dashboard reach them: through the real `gh`, `az` and `fj`. The one place they
/// are built.
pub(crate) fn real_hosts() -> Hosts<RealTools> {
    Hosts::new(RealTools)
}

impl Tools for RealTools {
    fn gh(&self, dir: Option<&Path>, args: &[&str]) -> Result<ToolOutput, ToolError> {
        let mut command = Command::new("gh");
        if let Some(dir) = dir {
            command.current_dir(dir);
        }
        command
            .args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .env("NO_COLOR", "1");
        output(&mut command)
    }

    fn az(&self, args: &[&str]) -> Result<ToolOutput, ToolError> {
        // Windows installs `az` as a `.cmd` launcher, which only starts by the path `az_program` finds.
        let mut command = Command::new(crate::program::az_program());
        command
            .args(args)
            .env("AZURE_CORE_ONLY_SHOW_ERRORS", "true")
            .env("AZURE_EXTENSION_USE_DYNAMIC_INSTALL", "no");
        output(&mut command)
    }

    fn fj(&self, dir: Option<&Path>, args: &[&str]) -> Result<ToolOutput, ToolError> {
        // `fj` is usually `fj.exe`; starting it by the path found on `PATH` also starts a Windows `.cmd` launcher.
        run_fj(&crate::program::program_on_path("fj"), dir, args)
    }

    fn git(&self, args: &[&str]) -> Result<ToolOutput, ToolError> {
        output(&mut git_command(args))
    }
}

/// git with `args`, limited the way `RealTools::git` runs it.
fn git_command(args: &[&str]) -> Command {
    let mut command = Command::new("git");
    // Never ask for credentials: standard input is closed, so a prompt could only hang or fail. A remote
    // named by a pull request's address is reached only over HTTP(S), or ssh where the user's `insteadOf`
    // sends it, never through another transport; `GIT_ALLOW_PROTOCOL` overrides the settings. Only the first
    // request may be redirected (git's default, kept even when the user's config says `true`), so an
    // http-to-https or renamed-repository redirect still works.
    command
        .args([
            "-c",
            "credential.interactive=never",
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "-c",
            "protocol.http.allow=always",
            "-c",
            "protocol.ssh.allow=always",
            "-c",
            "http.followRedirects=initial",
        ])
        .args(args)
        .env("GIT_ALLOW_PROTOCOL", "http:https:ssh")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE");
    command
}

/// Runs the `fj` at `program` with `args`, in `dir` when given.
fn run_fj(program: &Path, dir: Option<&Path>, args: &[&str]) -> Result<ToolOutput, ToolError> {
    let mut command = Command::new(program);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    command.args(args).env("NO_COLOR", "1");
    output(&mut command)
}

fn output(command: &mut Command) -> Result<ToolOutput, ToolError> {
    let output = command.output().map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            ToolError::NotInstalled
        } else {
            ToolError::Other(error.to_string())
        }
    })?;
    Ok(ToolOutput {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Reads and opens pull requests on their host, whichever host that is.
pub(crate) trait PrHost {
    /// The state of the pull request at `url`.
    ///
    /// # Errors
    ///
    /// Returns a problem that says what to do when `url` is not a supported pull request URL or the host
    /// cannot be read.
    fn state(&self, url: &str) -> Result<PrState, ToolProblem>;

    /// The head of the pull request at `url` and its state, read in one call to the host.
    ///
    /// # Errors
    ///
    /// Returns a problem when `url` is not a supported pull request URL, the host cannot be read, or it
    /// reports no branch or no valid commit.
    fn head(&self, url: &str) -> Result<Head, ToolProblem>;

    /// The pull request at `url` as `pr open` checks a recorded one: its state, its branches, and whether
    /// it comes from origin's repository, where `pr open` pushes.
    ///
    /// # Errors
    ///
    /// Returns a problem when `url` is not a supported pull request URL, the host cannot be read, or it
    /// reports no source or target branch.
    fn recorded(&self, origin: &Origin, url: &str) -> Result<RecordedPr, ToolProblem>;

    /// The open pull request from `branch` in origin's repository, if there is one.
    ///
    /// A pull request from a fork that happens to use the same branch name is skipped. `dir` is the
    /// worktree, where `gh` finds the repository from the git remotes.
    ///
    /// # Errors
    ///
    /// Returns a problem when origin's host is unknown or the host cannot list its pull requests.
    fn find_open(
        &self,
        dir: &Path,
        origin: &Origin,
        branch: &str,
    ) -> Result<Option<OpenPr>, ToolProblem>;

    /// Checks that the host will take `pr`, so that a refusal comes before anything is pushed.
    ///
    /// # Errors
    ///
    /// Returns a problem when origin's host is unknown or will not take the title or the description.
    fn check_new(&self, origin: &Origin, pr: &NewPr) -> Result<(), ToolProblem>;

    /// Opens `pr` in origin's repository and returns its URL. `dir` is the worktree.
    ///
    /// # Errors
    ///
    /// Returns a problem when origin's host is unknown or the host does not open the pull request.
    fn create(&self, dir: &Path, origin: &Origin, pr: &NewPr) -> Result<String, ToolProblem>;

    /// Checks that the host will take the description in `body_file`, so that a refusal comes before
    /// anything is pushed.
    ///
    /// # Errors
    ///
    /// Returns a problem when origin's host is unknown or will not take the description.
    fn check_body(&self, origin: &Origin, body_file: &Path) -> Result<(), ToolProblem>;

    /// Replaces the description of the open pull request at `url` in origin's repository with the
    /// contents of `body_file`, leaving its title alone.
    ///
    /// # Errors
    ///
    /// Returns a problem when origin's host is unknown or the host does not update the pull request.
    fn update_body(&self, origin: &Origin, url: &str, body_file: &Path) -> Result<(), ToolProblem>;

    /// Replies `reply`, one line, to the review comment at `link`.
    ///
    /// A GitHub review thread comment or an Azure DevOps thread gets the reply in its thread. A GitHub conversation
    /// comment or review body has no thread, so it gets one pull request comment that links it.
    ///
    /// # Errors
    ///
    /// Returns a problem when `link` is not a link to one comment of a supported pull request, or the host does
    /// not take the reply.
    fn reply_to_review_comment(&self, link: &str, reply: &str) -> Result<(), ToolProblem>;

    /// Resolves the review comment at `link` after its reply.
    ///
    /// A GitHub review thread is resolved and an Azure DevOps thread gets the status `fixed`. A GitHub conversation
    /// comment or review body cannot be resolved, so nothing is asked of the host.
    ///
    /// # Errors
    ///
    /// Returns a problem when `link` is not a link to one comment of a supported pull request, or the host does
    /// not resolve it.
    fn resolve_review_comment(&self, link: &str) -> Result<(), ToolProblem>;

    /// Watches the checks of the pull request at `url` until they have ended.
    ///
    /// The checks are those of its current head commit. Returns the CI outcome with the state the pull
    /// request had then. `activity` is told what the run is doing, and `progress` how far the checks are.
    /// It only reads: it never merges, pushes or updates the branch.
    ///
    /// # Errors
    ///
    /// Returns a problem when `url` is not a supported pull request URL or the host cannot be read.
    fn watch(
        &self,
        url: &str,
        options: &Options,
        clock: &dyn Clock,
        activity: &mut dyn FnMut(&str),
        progress: &mut dyn FnMut(&str),
    ) -> Result<Waited, ToolProblem>;
}

/// An open pull request of a branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpenPr {
    pub(crate) url: String,
    /// Its base branch, when the host said.
    pub(crate) base: Option<String>,
}

/// A pull request a run records, as `pr open` checks it before pushing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecordedPr {
    pub(crate) state: PrState,
    /// The branch it comes from.
    pub(crate) branch: String,
    /// The branch it targets.
    pub(crate) base: String,
    /// Whether that branch lives in origin's repository; `false` for a pull request from a fork.
    pub(crate) from_origin: bool,
}

/// A pull request to open: from `branch` into `base`, with the description in `body_file`.
pub(crate) struct NewPr<'a> {
    pub(crate) branch: &'a str,
    pub(crate) base: &'a str,
    pub(crate) title: &'a str,
    pub(crate) body_file: &'a Path,
}

/// The head of a pull request: its last commit and the branch it comes from, with its state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Head {
    pub(crate) state: PrState,
    /// The commit, in lowercase hex.
    pub(crate) commit: String,
    pub(crate) branch: String,
}

/// What one host does for `Hosts`; each host has its own adapter.
trait Adapter {
    fn state(&self, tools: &dyn Tools, url: &str) -> Result<PrState, ToolProblem>;
    fn head(&self, tools: &dyn Tools, url: &str) -> Result<Head, ToolProblem>;

    /// The pull request at `url`, with whether it comes from the repository of `origin`.
    fn recorded(
        &self,
        tools: &dyn Tools,
        origin: &Origin,
        url: &str,
    ) -> Result<RecordedPr, ToolProblem>;

    /// Checks that the host's checks can be watched at all, so a refusal is not asked again like a failed
    /// look. By default they can.
    fn check_watch(&self) -> Result<(), ToolProblem> {
        Ok(())
    }

    /// Why Jidoka reads no CI on this host at all, which is then the reason a run leaves Finish without it.
    /// By default CI is read.
    fn unsupported_ci(&self) -> Option<&'static str> {
        None
    }

    /// One consistent look at the pull request for a watch of its checks.
    fn snapshot(&self, tools: &dyn Tools, url: &str) -> Result<watch::Snapshot, ToolProblem>;

    /// The open pull request from `branch` in the repository of `origin`; `dir` is the worktree.
    fn find_open(
        &self,
        tools: &dyn Tools,
        dir: &Path,
        origin: &Origin,
        branch: &str,
    ) -> Result<Option<OpenPr>, ToolProblem>;

    /// Checks that the host will take `pr`. By default it takes every pull request.
    fn check_new(&self, _pr: &NewPr) -> Result<(), ToolProblem> {
        Ok(())
    }

    /// Opens `pr` in the repository of `origin` and returns its URL; `dir` is the worktree.
    fn create(
        &self,
        tools: &dyn Tools,
        dir: &Path,
        origin: &Origin,
        pr: &NewPr,
    ) -> Result<String, ToolProblem>;

    /// Checks that the host will take the description in `body_file`. By default it takes every one.
    fn check_body(&self, _body_file: &Path) -> Result<(), ToolProblem> {
        Ok(())
    }

    /// Replaces the description of the open pull request at `url` with `body_file`.
    fn update_body(
        &self,
        tools: &dyn Tools,
        url: &str,
        body_file: &Path,
    ) -> Result<(), ToolProblem>;

    /// Replies `reply` to `comment` on the pull request at the canonical URL `pull_request`.
    fn reply(
        &self,
        tools: &dyn Tools,
        pull_request: &str,
        comment: &Comment,
        reply: &str,
    ) -> Result<(), ToolProblem>;

    /// Resolves `comment` on the pull request at the canonical URL `pull_request`.
    fn resolve(
        &self,
        tools: &dyn Tools,
        pull_request: &str,
        comment: &Comment,
    ) -> Result<(), ToolProblem>;

    /// The failed checks of a failed watch of the pull request at `url`.
    ///
    /// A host that can fetch their logs adds the end of each log, and one that can look at the base branch
    /// says whether the check fails there too; by default there is neither.
    fn failures(&self, _tools: &dyn Tools, _url: &str, checks: &[CheckResult]) -> Vec<Failure> {
        checks
            .iter()
            .filter(|check| check.bucket == "fail")
            .map(|check| Failure {
                name: check.name.clone(),
                link: check.link.clone(),
                base_result: BaseResult::Unknown,
                excerpt: None,
            })
            .collect()
    }
}

/// Limit log lookups to three CI runs so a failing matrix does not delay the outcome.
const MAX_LOGS: usize = 3;
/// Limit base-branch lookups of Azure pipelines to three, so a failing matrix does not delay the outcome.
const MAX_BASE_LOOKUPS: usize = 3;
/// Keep the end of the failed log, where the cause is likely to be.
const LOG_LINES: usize = 40;
/// Cap the excerpt at 4 KiB so an unusually long line cannot flood the wait output.
const LOG_BYTES: usize = 4096;

/// The end of a log: its last lines, cut to a size that fits a screen.
fn excerpt(log: &str) -> Option<String> {
    let lines: Vec<&str> = log.lines().collect();
    let tail = lines[lines.len().saturating_sub(LOG_LINES)..].join("\n");
    if tail.trim().is_empty() {
        return None;
    }
    if tail.len() <= LOG_BYTES {
        return Some(tail);
    }
    let mut start = tail.len() - LOG_BYTES;
    while !tail.is_char_boundary(start) {
        start += 1;
    }
    Some(tail[start..].to_string())
}

/// The adapter of the host `url` belongs to: Azure Repos for an Azure DevOps Services URL, GitHub (or GitHub
/// Enterprise) for a `/pull/<number>` URL, Forgejo for a `/pulls/<number>` URL.
fn url_adapter(url: &str) -> Result<&'static dyn Adapter, ToolProblem> {
    // Only an absolute http(s) URL is handed to a tool, so a stored value can never become an option.
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(ToolProblem(format!(
            "The pull request is not an http(s) URL: {}",
            shown(url)
        )));
    }
    if is_azure_pr_url(url) {
        return Ok(&azure::Azure);
    }
    if github::pull_request(url).is_some() {
        return Ok(&github::GitHub);
    }
    if forgejo::PullRequest::parse(url).is_some() {
        return Ok(&forgejo::Forgejo);
    }
    Err(unsupported())
}

/// Why Jidoka cannot read CI for the pull request at `url`, when its host is one without CI support: Forgejo
/// (ADR-0055). `None` for a host whose CI is watched, and for an address no host reads, which the watch refuses.
pub(crate) fn unsupported_ci(url: &str) -> Option<&'static str> {
    url_adapter(url).ok()?.unsupported_ci()
}

/// The real pull request host: picks the GitHub, Azure Repos or Forgejo adapter from the pull request's URL,
/// and starts their tools through `tools`.
pub(crate) struct Hosts<T> {
    tools: T,
}

impl<T: Tools> Hosts<T> {
    pub(crate) fn new(tools: T) -> Self {
        Self { tools }
    }

    /// The adapter of the host origin belongs to.
    fn origin_adapter(origin: &Origin) -> Result<&'static dyn Adapter, ToolProblem> {
        match origin.host {
            Host::GitHub => Ok(&github::GitHub),
            Host::Azure(_) => Ok(&azure::Azure),
            Host::Forgejo(_) => Ok(&forgejo::Forgejo),
            Host::Unknown => Err(unknown_origin()),
        }
    }
}

impl<T: Tools> PrHost for Hosts<T> {
    fn state(&self, url: &str) -> Result<PrState, ToolProblem> {
        url_adapter(url)?.state(&self.tools, url)
    }

    fn head(&self, url: &str) -> Result<Head, ToolProblem> {
        let head = url_adapter(url)?.head(&self.tools, url)?;
        if head.branch.is_empty() {
            return Err(ToolProblem(
                "The host did not report the branch the pull request comes from.".into(),
            ));
        }
        let commit = &head.commit;
        if commit.len() < 4 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ToolProblem(
                "The host did not report a valid commit for the pull request.".into(),
            ));
        }
        Ok(Head {
            commit: commit.to_ascii_lowercase(),
            ..head
        })
    }

    fn recorded(&self, origin: &Origin, url: &str) -> Result<RecordedPr, ToolProblem> {
        let recorded = url_adapter(url)?.recorded(&self.tools, origin, url)?;
        if recorded.branch.is_empty() || recorded.base.is_empty() {
            return Err(ToolProblem(
                "The host did not report the branches of the pull request.".into(),
            ));
        }
        Ok(recorded)
    }

    fn find_open(
        &self,
        dir: &Path,
        origin: &Origin,
        branch: &str,
    ) -> Result<Option<OpenPr>, ToolProblem> {
        Self::origin_adapter(origin)?.find_open(&self.tools, dir, origin, branch)
    }

    fn check_new(&self, origin: &Origin, pr: &NewPr) -> Result<(), ToolProblem> {
        Self::origin_adapter(origin)?.check_new(pr)
    }

    fn create(&self, dir: &Path, origin: &Origin, pr: &NewPr) -> Result<String, ToolProblem> {
        Self::origin_adapter(origin)?.create(&self.tools, dir, origin, pr)
    }

    fn check_body(&self, origin: &Origin, body_file: &Path) -> Result<(), ToolProblem> {
        Self::origin_adapter(origin)?.check_body(body_file)
    }

    fn update_body(&self, origin: &Origin, url: &str, body_file: &Path) -> Result<(), ToolProblem> {
        Self::origin_adapter(origin)?.update_body(&self.tools, url, body_file)
    }

    fn reply_to_review_comment(&self, link: &str, reply: &str) -> Result<(), ToolProblem> {
        let link = CommentLink::parse(link).map_err(ToolProblem)?;
        let pull_request = canonical_pull_request(&link);
        url_adapter(&pull_request)?.reply(&self.tools, &pull_request, &link.comment, reply)
    }

    fn resolve_review_comment(&self, link: &str) -> Result<(), ToolProblem> {
        let link = CommentLink::parse(link).map_err(ToolProblem)?;
        let pull_request = canonical_pull_request(&link);
        url_adapter(&pull_request)?.resolve(&self.tools, &pull_request, &link.comment)
    }

    fn watch(
        &self,
        url: &str,
        options: &Options,
        clock: &dyn Clock,
        activity: &mut dyn FnMut(&str),
        progress: &mut dyn FnMut(&str),
    ) -> Result<Waited, ToolProblem> {
        let adapter = url_adapter(url)?;
        adapter.check_watch()?;
        let pr = watch::PullRequest {
            adapter,
            tools: &self.tools,
            url,
        };
        watch::watch(&pr, options, clock, activity, progress)
    }
}

/// The pull request of a review comment link as one `https://` URL, whatever spelling the link used.
///
/// The link names it by the decoded, lower-case parts of its URL, so `/PULL/7`, a percent-escaped owner and a
/// legacy `visualstudio.com` link all lead to the URL an adapter reads.
fn canonical_pull_request(link: &CommentLink) -> String {
    let mut parts = link.pull_request.iter();
    let host = parts.next().map(String::as_str).unwrap_or_default();
    let path: Vec<String> = parts.map(|part| encode_segment(part)).collect();
    format!("https://{host}/{}", path.join("/"))
}

fn unsupported() -> ToolProblem {
    ToolProblem("Only GitHub, Azure Repos and Forgejo pull requests can be read.".into())
}

/// Whether `url` is an Azure DevOps Services pull request URL, in its canonical or legacy form.
fn is_azure_pr_url(url: &str) -> bool {
    url.starts_with("https://dev.azure.com/")
        || url
            .strip_prefix("https://")
            .and_then(|rest| rest.split('/').next())
            .is_some_and(|host| host.ends_with(".visualstudio.com"))
}

/// The pull request host a repository uses, as `jidoka pr open` and `jidoka doctor` see it.
pub(crate) enum Host {
    GitHub,
    Azure(AzureRepo),
    /// codeberg.org, or a server chosen with `jidoka.prProvider forgejo` (ADR-0055).
    Forgejo(ForgejoRepo),
    /// Neither the origin URL nor `jidoka.prProvider` names a supported host.
    Unknown,
}

/// The origin URL and the host it belongs to.
pub(crate) struct Origin {
    pub(crate) url: String,
    pub(crate) host: Host,
}

/// Works out the pull request host from origin and the `jidoka.prProvider` override.
///
/// `git` answers a read-only git question in the repository, or `None` when git fails. A codeberg.org origin
/// is Forgejo without the override; `jidoka.forgejoUrl` gives a Forgejo server's web address when it differs
/// from origin's host.
///
/// # Errors
///
/// Returns a problem that says what to fix when origin is missing, the override is unknown, an Azure
/// override lacks its settings or does not match origin, origin is not a valid Azure URL, or a Forgejo origin
/// names no repository or has an invalid `jidoka.forgejoUrl`.
pub(crate) fn detect_host(git: &dyn Fn(&[&str]) -> Option<String>) -> Result<Origin, ToolProblem> {
    let remote = git(&["remote", "get-url", "origin"]).ok_or_else(|| {
        ToolProblem("Cannot identify the repository provider: origin is not configured.".into())
    })?;
    let forgejo = || {
        let server = git(&["config", "--get", "jidoka.forgejoUrl"]);
        ForgejoRepo::from_remote(&remote, server.as_deref()).map(Host::Forgejo)
    };
    let host = match git(&["config", "--get", "jidoka.prProvider"]).as_deref() {
        None => match AzureRepo::from_remote(&remote)? {
            Some(repo) => Host::Azure(repo),
            None if github::is_remote(&remote) => Host::GitHub,
            None if forgejo::is_codeberg(&remote) => forgejo()?,
            None => Host::Unknown,
        },
        Some("github") => Host::GitHub,
        Some("azure") => azure_override(git, &remote)?.map_or(Host::Unknown, Host::Azure),
        Some("forgejo") => forgejo()?,
        Some(_) => {
            return Err(ToolProblem(
                "Unknown jidoka.prProvider; choose github, azure or forgejo.".into(),
            ));
        }
    };
    Ok(Origin { url: remote, host })
}

/// The Azure repository the `jidoka.azure*` settings name, checked against origin's `remote`.
fn azure_override(
    git: &dyn Fn(&[&str]) -> Option<String>,
    remote: &str,
) -> Result<Option<AzureRepo>, ToolProblem> {
    let get = |key: &str| {
        git(&["config", "--get", key]).ok_or_else(|| {
            ToolProblem(format!(
                "Set git config {key} for the Azure provider override."
            ))
        })
    };
    let org = get("jidoka.azureOrganization")?;
    let project = get("jidoka.azureProject")?;
    let repo = get("jidoka.azureRepository")?;
    let url = format!(
        "https://dev.azure.com/{}/{}/_git/{}",
        encode_segment(&org),
        encode_segment(&project),
        encode_segment(&repo)
    );
    let selected = AzureRepo::from_remote(&url)?;
    match AzureRepo::from_remote(remote)? {
        Some(actual) if Some(&actual) != selected.as_ref() => {
            return Err(ToolProblem(
                "Azure provider configuration does not match origin.".into(),
            ));
        }
        None if get("jidoka.azureOrigin")? != remote => {
            return Err(ToolProblem(
                "Azure provider configuration does not match origin.".into(),
            ));
        }
        _ => {}
    }
    Ok(selected)
}

pub(crate) fn unknown_origin() -> ToolProblem {
    ToolProblem("Cannot identify the repository provider from origin; set git config jidoka.prProvider github for a GitHub Enterprise repository, or jidoka.prProvider forgejo for a Forgejo server.".into())
}

/// Checks, before anything is pushed, that pull requests can be opened from `origin`.
///
/// Its host must be known, and an Azure origin must push to the repository it names. `git` answers a
/// read-only git question in the repository, or `None` when git fails.
///
/// # Errors
///
/// Returns a problem that says what to fix when the host is unknown or the push destination differs.
pub(crate) fn check_origin(
    origin: &Origin,
    git: &dyn Fn(&[&str]) -> Option<String>,
) -> Result<(), ToolProblem> {
    let selected = match &origin.host {
        Host::GitHub | Host::Forgejo(_) => return Ok(()),
        Host::Unknown => return Err(unknown_origin()),
        Host::Azure(repo) => repo,
    };
    let push_urls = git(&["remote", "get-url", "--push", "--all", "origin"])
        .ok_or_else(|| ToolProblem("Cannot read the push destination of origin.".into()))?;
    let differs = |url: &str| match AzureRepo::from_remote(url) {
        Ok(Some(repo)) => &repo != selected,
        Ok(None) => url != origin.url,
        Err(_) => true,
    };
    if push_urls.is_empty() || push_urls.lines().any(differs) {
        return Err(ToolProblem(
            "The push destination of origin does not match the Azure repository.".into(),
        ));
    }
    Ok(())
}

/// A rejected or failed push of `branch` to `origin` as a message that says what to do.
///
/// Git's own output is not shown for an Azure origin, the same as Azure CLI output.
pub(crate) fn push_problem(origin: &Origin, branch: &str, error: &str) -> ToolProblem {
    if matches!(origin.host, Host::Azure(_)) {
        return ToolProblem("Git could not push to the Azure repository. Check Git authentication and branch permissions.".into());
    }
    let lower = error.to_lowercase();
    let detail = shown(last_line(error));
    if lower.contains("rejected")
        || lower.contains("non-fast-forward")
        || lower.contains("fetch first")
    {
        return ToolProblem(format!(
            "origin rejected the push of {branch}: it has commits this branch does not. Merge the remote branch or the base into it with a normal merge, never a force-push, and try again. ({detail})"
        ));
    }
    if lower.contains("authentication failed")
        || lower.contains("could not read username")
        || lower.contains("permission denied")
        || lower.contains("publickey")
    {
        // Git prints a failing credential helper's complaint before the final `fatal:` line, so show every line.
        let all_lines = error
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" / ");
        return ToolProblem(format!(
            "git is not allowed to push to origin. Read git's output below first: a credential helper that crashes is not fixed by signing in. Otherwise sign in (for example `gh auth login`, or set up your SSH key or credential helper; `git config --show-origin --get-all credential.helper` lists the helpers git uses) and try again. ({})",
            shown(&all_lines)
        ));
    }
    if lower.contains("could not resolve host") || lower.contains("unable to access") {
        return ToolProblem(format!(
            "Could not reach origin. Check your network connection and try again. ({detail})"
        ));
    }
    ToolProblem(format!("Pushing {branch} to origin failed: {detail}"))
}

/// What is percent-encoded in an Azure URL path segment: everything but letters, digits and the unreserved
/// `-`, `.`, `_` and `~` of RFC 3986, so a name like `my-repo` appears as Azure itself shows it.
const URL_SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// `value` percent-encoded as one segment of an Azure URL path.
pub(crate) fn encode_segment(value: &str) -> String {
    percent_encoding::utf8_percent_encode(value, URL_SEGMENT).to_string()
}

/// An in-memory pull request host for the tests of its callers.
#[cfg(test)]
pub(crate) struct FakeHost {
    answers: std::sync::Mutex<Vec<Result<Head, String>>>,
    /// The answers of `find_open`, in turn; the last one repeats.
    open: std::sync::Mutex<Vec<Option<OpenPr>>>,
    /// The URL `create` opens, or its problem.
    created: Result<String, String>,
    /// The CI outcome `watch` gives an open pull request.
    ci: crate::pr::wait::Outcome,
    /// The checks `watch` reports for a pull request that is no longer open.
    ended_checks: Vec<crate::pr::wait::CheckResult>,
    /// The base of a pull request `recorded` reads, and whether it comes from origin's repository.
    recorded_as: (String, bool),
    /// What `reply_to_review_comment` gives: nothing, or its problem.
    replied: Result<(), String>,
    /// What `resolve_review_comment` gives: nothing, or its problem.
    resolved: Result<(), String>,
    calls: std::sync::Mutex<Vec<String>>,
}

#[cfg(test)]
impl FakeHost {
    /// Answers each call with the next answer, whatever the pull request; the last answer repeats. An error
    /// answer is the problem's message.
    pub(crate) fn new(answers: Vec<Result<Head, String>>) -> Self {
        Self {
            answers: std::sync::Mutex::new(answers),
            open: std::sync::Mutex::new(vec![None]),
            created: Err("The fake host opens no pull request.".into()),
            ci: crate::pr::wait::Outcome::Passed,
            ended_checks: Vec::new(),
            recorded_as: ("develop".into(), true),
            replied: Ok(()),
            resolved: Ok(()),
            calls: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// No pull request is open, and creating one opens `url`.
    pub(crate) fn opening(url: &str) -> Self {
        Self {
            created: Ok(url.into()),
            ..Self::new(Vec::new())
        }
    }

    /// `watch` reports `checks` (name, bucket) for a pull request that is no longer open.
    pub(crate) fn ended_with_checks(mut self, checks: &[(&str, &str)]) -> Self {
        self.ended_checks = checks
            .iter()
            .map(|(name, bucket)| crate::pr::wait::CheckResult {
                name: (*name).into(),
                bucket: (*bucket).into(),
                link: format!("https://example.com/{name}"),
            })
            .collect();
        self
    }

    /// `open` is open already.
    pub(crate) fn with_open(open: OpenPr) -> Self {
        Self::new(Vec::new()).listing(open)
    }

    /// `find_open` lists `open` for the branch.
    pub(crate) fn listing(self, open: OpenPr) -> Self {
        *self.open.lock().expect("the answers are not poisoned") = vec![Some(open)];
        self
    }

    /// No pull request is open, and creating one fails with `problem`.
    pub(crate) fn failing_create(problem: &str) -> Self {
        Self {
            created: Err(problem.into()),
            ..Self::new(Vec::new())
        }
    }

    /// Answers with `states` in turn, for a pull request from branch `feature` at commit `abc1234`.
    pub(crate) fn states(states: &[PrState]) -> Self {
        Self::new(
            states
                .iter()
                .map(|&state| {
                    Ok(Head {
                        state,
                        commit: "abc1234".into(),
                        branch: "feature".into(),
                    })
                })
                .collect(),
        )
    }

    /// `recorded` reads a pull request into `base`, from origin's repository or, with `from_origin` false, a fork.
    pub(crate) fn recording(self, base: &str, from_origin: bool) -> Self {
        Self {
            recorded_as: (base.into(), from_origin),
            ..self
        }
    }

    /// `reply_to_review_comment` fails with `problem`.
    pub(crate) fn failing_replies(self, problem: &str) -> Self {
        Self {
            replied: Err(problem.into()),
            ..self
        }
    }

    /// `resolve_review_comment` fails with `problem`.
    pub(crate) fn failing_resolves(self, problem: &str) -> Self {
        Self {
            resolved: Err(problem.into()),
            ..self
        }
    }

    /// `watch` gives an open pull request the CI outcome `ci` instead of `passed`.
    pub(crate) fn with_ci(self, ci: crate::pr::wait::Outcome) -> Self {
        Self { ci, ..self }
    }

    /// The calls so far, as `state <url>`, `head <url>`, `recorded <url>`, `watch <url>`, `find_open <branch>`,
    /// `check_new <branch>`, `create <branch> into <base>: <title>`, `check_body`, `update_body <url>`,
    /// `reply <link>: <reply>` or `resolve <link>`.
    pub(crate) fn calls(&self) -> Vec<String> {
        self.calls
            .lock()
            .expect("the call log is not poisoned")
            .clone()
    }

    fn record(&self, call: String) {
        self.calls
            .lock()
            .expect("the call log is not poisoned")
            .push(call);
    }

    fn answer(&self, call: &str, url: &str) -> Result<Head, ToolProblem> {
        self.record(format!("{call} {url}"));
        next(&self.answers).map_err(ToolProblem)
    }
}

/// The next of `answers`; the last one repeats.
#[cfg(test)]
fn next<T: Clone>(answers: &std::sync::Mutex<Vec<T>>) -> T {
    let mut answers = answers.lock().expect("the answers are not poisoned");
    if answers.len() > 1 {
        answers.remove(0)
    } else {
        answers
            .first()
            .expect("the fake host has an answer")
            .clone()
    }
}

#[cfg(test)]
impl PrHost for FakeHost {
    fn state(&self, url: &str) -> Result<PrState, ToolProblem> {
        self.answer("state", url).map(|head| head.state)
    }

    fn head(&self, url: &str) -> Result<Head, ToolProblem> {
        self.answer("head", url)
    }

    /// The next answer's state and branch, with the base and origin set by `recording`.
    fn recorded(&self, _origin: &Origin, url: &str) -> Result<RecordedPr, ToolProblem> {
        let head = self.answer("recorded", url)?;
        let (base, from_origin) = self.recorded_as.clone();
        Ok(RecordedPr {
            state: head.state,
            branch: head.branch,
            base,
            from_origin,
        })
    }

    fn find_open(
        &self,
        _dir: &Path,
        _origin: &Origin,
        branch: &str,
    ) -> Result<Option<OpenPr>, ToolProblem> {
        self.record(format!("find_open {branch}"));
        Ok(next(&self.open))
    }

    fn check_new(&self, _origin: &Origin, pr: &NewPr) -> Result<(), ToolProblem> {
        self.record(format!("check_new {}", pr.branch));
        Ok(())
    }

    fn create(&self, _dir: &Path, _origin: &Origin, pr: &NewPr) -> Result<String, ToolProblem> {
        self.record(format!(
            "create {} into {}: {}",
            pr.branch, pr.base, pr.title
        ));
        self.created.clone().map_err(ToolProblem)
    }

    fn check_body(&self, _origin: &Origin, _body_file: &Path) -> Result<(), ToolProblem> {
        self.record("check_body".into());
        Ok(())
    }

    fn update_body(
        &self,
        _origin: &Origin,
        url: &str,
        _body_file: &Path,
    ) -> Result<(), ToolProblem> {
        self.record(format!("update_body {url}"));
        Ok(())
    }

    fn reply_to_review_comment(&self, link: &str, reply: &str) -> Result<(), ToolProblem> {
        self.record(format!("reply {link}: {reply}"));
        self.replied.clone().map_err(ToolProblem)
    }

    fn resolve_review_comment(&self, link: &str) -> Result<(), ToolProblem> {
        self.record(format!("resolve {link}"));
        self.resolved.clone().map_err(ToolProblem)
    }

    /// Answers at once with the next answer's state and commit: `not-open` for a merged or closed pull
    /// request, else the CI outcome the fake was given.
    fn watch(
        &self,
        url: &str,
        _options: &Options,
        _clock: &dyn Clock,
        activity: &mut dyn FnMut(&str),
        _progress: &mut dyn FnMut(&str),
    ) -> Result<Waited, ToolProblem> {
        use crate::pr::wait::{BaseState, Outcome};
        let head = self.answer("watch", url)?;
        let outcome = match head.state {
            PrState::Open | PrState::Draft => self.ci,
            _ => Outcome::NotOpen,
        };
        let waited = Waited {
            outcome,
            exit_code: outcome.exit_code(),
            pull_request: url.into(),
            head: head.commit,
            new_head: None,
            base: BaseState::UpToDate,
            checks: if outcome == Outcome::NotOpen {
                self.ended_checks.clone()
            } else {
                Vec::new()
            },
            failures: Vec::new(),
            state: head.state,
        };
        activity(&crate::pr::wait::activity_text(&waited));
        Ok(waited)
    }
}

#[cfg(test)]
mod tests;
