//! Forgejo repositories: codeberg.org, or a server chosen with `git config jidoka.prProvider forgejo`
//! (ADR-0055). Jidoka reaches them with forgejo-cli (`fj`).

use super::{
    Adapter, Head, Host, NewPr, OpenPr, Origin, RecordedPr, ToolError, ToolOutput, ToolProblem,
    Tools, detect_host,
    github::{owner_repo, split_remote},
    unsupported,
    watch::Snapshot,
};
use crate::{
    git::{first_line, last_line},
    pr::state::PrState,
    run::Comment,
    run::inspect::shown,
};
use std::path::Path;

/// The one Forgejo server recognised by its name; any other needs `jidoka.prProvider forgejo`.
const CODEBERG: &str = "codeberg.org";

/// A Forgejo repository identified by its origin URL.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ForgejoRepo {
    /// The lower-case host name of the server, without user or port.
    pub(crate) host: String,
    /// What `fj -H` takes: the host name, or the address `jidoka.forgejoUrl` gives.
    pub(crate) server: String,
    pub(crate) owner: String,
    pub(crate) repository: String,
}

impl ForgejoRepo {
    /// The Forgejo repository `remote` names, in its HTTPS, HTTP, SSH or scp-like spelling, with or without
    /// `.git`; the user and port are ignored. `server` is the value of `jidoka.forgejoUrl`, for a server whose
    /// web address differs from origin's host.
    ///
    /// # Errors
    ///
    /// Returns a problem when `remote` does not name one repository, or `server` is not an http(s) address. A host,
    /// owner or repository name that `fj` or git could misread, such as one that starts with `-`, is refused too.
    pub(crate) fn from_remote(remote: &str, server: Option<&str>) -> Result<Self, ToolProblem> {
        let (origin_host, path) = split_remote(remote).ok_or_else(unreadable)?;
        let (owner, repository) = owner_repo(path).ok_or_else(unreadable)?;
        if !authority_ok(&origin_host) || !name_ok(owner) || !name_ok(repository) {
            return Err(unreadable());
        }
        let (host, server) = match server {
            Some(address) => {
                let address = address.trim().trim_end_matches('/');
                (server_host(address)?, address.to_owned())
            }
            None => (origin_host.clone(), origin_host),
        };
        Ok(Self {
            host,
            server,
            owner: owner.to_owned(),
            repository: repository.to_owned(),
        })
    }
}

/// Whether `remote` is a codeberg.org remote, in any of its usual spellings.
pub(super) fn is_codeberg(remote: &str) -> bool {
    split_remote(remote).is_some_and(|(host, _)| host == CODEBERG)
}

fn unreadable() -> ToolProblem {
    ToolProblem(
        "Cannot read the Forgejo owner and repository from origin; use a remote like https://<host>/<owner>/<repository>."
            .into(),
    )
}

/// The lower-case host name of the `jidoka.forgejoUrl` address `address`, which must be a plain http(s) URL.
fn server_host(address: &str) -> Result<String, ToolProblem> {
    let invalid = || {
        ToolProblem(
            "Set git config jidoka.forgejoUrl to the web address of the Forgejo server, such as https://git.example.com."
                .into(),
        )
    };
    let rest = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"))
        .ok_or_else(invalid)?;
    let mut parts = rest.split('/');
    let authority = parts.next().unwrap_or_default();
    // A user name, password, query, escape or space does not belong in the address `fj` is given.
    if !authority_ok(authority) || !parts.all(name_ok) {
        return Err(invalid());
    }
    let host = authority.split(':').next().unwrap_or_default();
    if host.is_empty() {
        return Err(invalid());
    }
    Ok(host.to_ascii_lowercase())
}

/// Whether `authority`, a server's host name with an optional port, is one `fj` and git cannot misread: letters,
/// digits, `.`, `-`, `:` and the brackets of an IPv6 address, not starting with `-`.
fn authority_ok(authority: &str) -> bool {
    !authority.is_empty()
        && !authority.starts_with('-')
        && authority
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c))
}

/// The Forgejo adapter: opens a pull request with `fj` and reads its state with `fj pr view` and its head commit
/// with `git ls-remote`. Everything else is refused, naming ADR-0055.
pub(super) struct Forgejo;

impl Adapter for Forgejo {
    fn state(&self, tools: &dyn Tools, url: &str) -> Result<PrState, ToolProblem> {
        state(&view(tools, &PullRequest::of(url)?)?)
    }

    /// The state and branch from `fj pr view`, and the commit from the server's `refs/pull/<n>/head`.
    fn head(&self, tools: &dyn Tools, url: &str) -> Result<Head, ToolProblem> {
        let pull_request = PullRequest::of(url)?;
        let view = view(tools, &pull_request)?;
        Ok(Head {
            state: state(&view)?,
            branch: branches(&view)?.branch,
            commit: head_commit(tools, &pull_request)?,
        })
    }

    fn recorded(
        &self,
        tools: &dyn Tools,
        _origin: &Origin,
        url: &str,
    ) -> Result<RecordedPr, ToolProblem> {
        let view = view(tools, &PullRequest::of(url)?)?;
        let branches = branches(&view)?;
        Ok(RecordedPr {
            state: state(&view)?,
            branch: branches.branch,
            base: branches.base,
            from_origin: branches.from_origin,
        })
    }

    fn check_watch(&self) -> Result<(), ToolProblem> {
        Err(no_ci_to_watch())
    }

    fn snapshot(&self, _tools: &dyn Tools, _url: &str) -> Result<Snapshot, ToolProblem> {
        Err(no_ci_to_watch())
    }

    fn unsupported_ci(&self) -> Option<&'static str> {
        Some(NO_CI)
    }

    /// Finds nothing without asking: `fj` cannot list the pull requests of a branch, so a pull request opened by
    /// hand is not found and `fj`'s own error says it exists (ADR-0055).
    fn find_open(
        &self,
        _tools: &dyn Tools,
        _dir: &Path,
        _origin: &Origin,
        _branch: &str,
    ) -> Result<Option<OpenPr>, ToolProblem> {
        Ok(None)
    }

    /// `fj pr create` with the description from the file, so `fj` never opens an editor; the number comes from
    /// its line `created pull request #<n>: <title>`, which is always English when its output goes to a pipe.
    fn create(
        &self,
        tools: &dyn Tools,
        dir: &Path,
        origin: &Origin,
        pr: &NewPr,
    ) -> Result<String, ToolProblem> {
        let Host::Forgejo(repo) = &origin.host else {
            return Err(ToolProblem("origin is not a Forgejo repository.".into()));
        };
        let repository = format!("{}/{}", repo.owner, repo.repository);
        let body = pr.body_file.display().to_string();
        // `--host=` keeps the server one value, never an option of its own.
        let host = format!("--host={}", repo.server);
        let args = [
            host.as_str(),
            "pr",
            "create",
            "--repo",
            &repository,
            "--base",
            pr.base,
            "--head",
            pr.branch,
            "--body-file",
            &body,
            // The title is the one positional value; `--` keeps a title that starts with `-` from being an option.
            "--",
            pr.title,
        ];
        let output = run_fj(tools, Some(dir), &repo.server, &args)?;
        if output.code != Some(0) {
            return Err(problem("pr create", &repo.server, &output));
        }
        let number = output
            .stdout
            .lines()
            .find_map(|line| line.trim().strip_prefix("created pull request #"))
            .and_then(|rest| rest.split(':').next())
            .filter(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| {
                ToolProblem(format!(
                    "`fj pr create` did not print the number of the pull request: {}",
                    shown(first_line(&output.stdout))
                ))
            })?;
        let web = if repo.server.contains("://") {
            repo.server.clone()
        } else {
            format!("https://{}", repo.server)
        };
        Ok(format!(
            "{web}/{}/{}/pulls/{number}",
            repo.owner, repo.repository
        ))
    }

    fn update_body(
        &self,
        _tools: &dyn Tools,
        _url: &str,
        _body_file: &Path,
    ) -> Result<(), ToolProblem> {
        Err(not_supported(
            "Refreshing the description of a pull request",
        ))
    }

    fn reply(
        &self,
        _tools: &dyn Tools,
        _pull_request: &str,
        _comment: &Comment,
        _reply: &str,
    ) -> Result<(), ToolProblem> {
        Err(not_supported("Replying to review comments"))
    }

    fn resolve(
        &self,
        _tools: &dyn Tools,
        _pull_request: &str,
        _comment: &Comment,
    ) -> Result<(), ToolProblem> {
        Err(not_supported("Resolving review comments"))
    }
}

/// Why a run on Forgejo leaves Finish without CI: Jidoka reads no CI there (ADR-0055).
const NO_CI: &str = "CI is not supported on Forgejo";

/// The refusal of `jidoka pr wait` on a Forgejo pull request, which says what to do instead.
fn no_ci_to_watch() -> ToolProblem {
    ToolProblem(format!(
        "{NO_CI} (ADR-0055), so there is no CI to wait for; leaving Finish skips the CI gate by itself."
    ))
}

/// A refusal of something Forgejo's basic support leaves out.
fn not_supported(what: &str) -> ToolProblem {
    ToolProblem(format!(
        "{what} is not supported on Forgejo yet (ADR-0055)."
    ))
}

/// A Forgejo pull request as its web address names it: `<web>/<owner>/<repository>/pulls/<number>`.
pub(super) struct PullRequest {
    /// The web address of the server, such as `https://codeberg.org`.
    web: String,
    owner: String,
    repository: String,
    number: String,
}

impl PullRequest {
    /// The pull request `url` points to, also from a link to one of its pages (`/files`) or comments.
    ///
    /// Every `/pulls/<number>` address is taken as Forgejo's: GitHub writes `/pull/<number>` and Azure Repos
    /// `/pullrequest/<number>`, so the address alone tells the host, also on a self-hosted server. `None` for an
    /// address that is not http(s) or names no owner and repository, and for a host, path, owner or repository
    /// with anything but letters, digits and `.`, `-`, `_` (`:` and `[]` in the host), or that starts with `-`.
    pub(super) fn parse(url: &str) -> Option<Self> {
        let page = url.split(['?', '#']).next().unwrap_or(url);
        let (scheme, rest) = page.split_once("://")?;
        if !matches!(scheme, "https" | "http") {
            return None;
        }
        let parts: Vec<&str> = rest.split('/').collect();
        let number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        // The last /pulls/<number>, so a repository that is itself called pulls still works.
        let at = (0..parts.len().saturating_sub(1))
            .rev()
            .find(|&at| parts[at] == "pulls" && number(parts[at + 1]))?;
        // The server's address (with any path it is served under), then the owner and the repository.
        let [server @ .., owner, repository] = &parts[..at] else {
            return None;
        };
        let (authority, path) = server.split_first()?;
        if !authority_ok(authority)
            || !path.iter().all(|part| name_ok(part))
            || !name_ok(owner)
            || !name_ok(repository)
        {
            return None;
        }
        Some(Self {
            web: format!("{scheme}://{}", server.join("/")),
            owner: (*owner).to_string(),
            repository: (*repository).to_string(),
            number: parts[at + 1].to_string(),
        })
    }

    fn of(url: &str) -> Result<Self, ToolProblem> {
        Self::parse(url).ok_or_else(unsupported)
    }

    /// The host name of the server, without its port.
    fn host(&self) -> &str {
        let authority = self.web.split_once("://").map_or("", |(_, rest)| rest);
        let authority = authority.split('/').next().unwrap_or_default();
        authority.split(':').next().unwrap_or_default()
    }

    /// What `fj -H` takes: the host name for an `https://<host>` server, as `jidoka doctor` names it, otherwise the
    /// whole address.
    fn server(&self) -> &str {
        self.web
            .strip_prefix("https://")
            .filter(|host| !host.contains('/'))
            .unwrap_or(&self.web)
    }
}

/// Whether `name` is a Forgejo owner or repository name that is safe to hand to `fj` and git.
fn name_ok(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// The branches of a pull request, as `fj pr view` names them.
struct Branches {
    /// The branch it comes from, without the repository of a fork.
    branch: String,
    base: String,
    /// Whether it comes from the repository it targets; `false` for a pull request from a fork.
    from_origin: bool,
}

/// What `fj pr view` prints about the pull request.
///
/// Its output starts with the title line, then `By <user> - <State> - +<added> -<removed>` and
/// ``From `<branch>` into `<base>` ``, where a fork's branch reads `<owner>/<repository>:<branch>`. When the output
/// goes to a pipe it is English, without colours, and the dash is `-`; the fancy `—` is read too.
fn view(tools: &dyn Tools, pull_request: &PullRequest) -> Result<String, ToolProblem> {
    let id = format!(
        "{}/{}#{}",
        pull_request.owner, pull_request.repository, pull_request.number
    );
    let server = pull_request.server();
    let host = format!("--host={server}");
    let output = run_fj(tools, None, server, &[&host, "pr", "view", &id])?;
    if output.code != Some(0) {
        return Err(problem("pr view", server, &output));
    }
    Ok(output.stdout)
}

/// The state in the `By` line of `fj pr view`'s output `view`. The title is the first line and can say anything,
/// so the lines after it are read by position.
fn state(view: &str) -> Result<PrState, ToolProblem> {
    let by = view.lines().nth(1).unwrap_or_default();
    let words: Vec<&str> = by.split_whitespace().collect();
    let state = match words[..] {
        ["By", _, _, state, ..] => state,
        _ => "none",
    };
    match state {
        "Open" => Ok(PrState::Open),
        "Draft" => Ok(PrState::Draft),
        "Merged" => Ok(PrState::Merged),
        "Closed" => Ok(PrState::Closed),
        other => Err(ToolProblem(format!(
            "Forgejo reported an unknown pull request state: {}",
            shown(other)
        ))),
    }
}

/// The branches in the `From` line of `fj pr view`'s output `view`, the line after the state. Only the head and
/// a recorded pull request need them, so reading the state never depends on this line.
fn branches(view: &str) -> Result<Branches, ToolProblem> {
    let line = view.lines().nth(2).unwrap_or_default().trim();
    let (head, base) = line
        .strip_prefix("From `")
        .and_then(|rest| rest.strip_suffix('`'))
        .and_then(|rest| rest.split_once("` into `"))
        .ok_or_else(|| {
            ToolProblem(format!(
                "`fj pr view` did not print the branches of the pull request (``From `<branch>` into `<base>` ``): {}",
                shown(line)
            ))
        })?;
    // A git branch name cannot hold a colon, so one marks a fork's `<owner>/<repository>:<branch>`.
    let (from_origin, branch) = match head.rsplit_once(':') {
        Some((_, branch)) => (false, branch),
        None => (true, head),
    };
    Ok(Branches {
        branch: branch.to_string(),
        base: base.to_string(),
        from_origin,
    })
}

/// The commit of the pull request's `refs/pull/<number>/head`, read with `git ls-remote`.
///
/// When the current directory's origin is the pull request's repository, git asks origin, the way it already
/// reaches it, so a repository reached only over ssh works too. Otherwise git asks the server over HTTPS (HTTP for
/// an `http://` server) with git's own credentials, since a pull request address names no other remote.
fn head_commit(tools: &dyn Tools, pull_request: &PullRequest) -> Result<String, ToolProblem> {
    let reference = format!("refs/pull/{}/head", pull_request.number);
    let output = if origin_is(tools, pull_request) {
        let output = run_git(tools, &["ls-remote", "origin", &reference])?;
        if output.code != Some(0) {
            return Err(ToolProblem(format!(
                "git could not read {reference} from origin. ({})",
                shown(last_line(&output.stderr))
            )));
        }
        output
    } else {
        let remote = format!(
            "{}/{}/{}.git",
            pull_request.web, pull_request.owner, pull_request.repository
        );
        let output = run_git(tools, &["ls-remote", "--", &remote, &reference])?;
        if output.code != Some(0) {
            let host = pull_request.host();
            return Err(ToolProblem(format!(
                "git could not read {reference} from {remote}; check that git can reach the repository over HTTPS (a private repository needs git credentials for it). If you reach it over ssh, let git use ssh for this server, for example `git config --global url.git@{host}:.insteadOf {}/`, or run the command in a clone whose origin is this repository. ({})",
                pull_request.web,
                shown(last_line(&output.stderr))
            )));
        }
        output
    };
    output
        .stdout
        .lines()
        .find_map(|line| {
            let (commit, name) = line.split_once('\t')?;
            (name.trim() == reference).then(|| commit.trim().to_string())
        })
        .ok_or_else(|| {
            ToolProblem(format!(
                "The Forgejo server has no {reference} for the pull request."
            ))
        })
}

/// Whether the current directory's origin is the repository of `pull_request`: a Forgejo origin, as
/// `jidoka pr open` sees it, on the same server with the same owner and repository.
fn origin_is(tools: &dyn Tools, pull_request: &PullRequest) -> bool {
    let git = |args: &[&str]| {
        let output = tools
            .git(args)
            .ok()
            .filter(|output| output.code == Some(0))?;
        let text = output.stdout.trim();
        (!text.is_empty()).then(|| text.to_string())
    };
    matches!(
        detect_host(&git),
        Ok(Origin { host: Host::Forgejo(repo), .. })
            if repo.host.eq_ignore_ascii_case(pull_request.host())
                && repo.owner.eq_ignore_ascii_case(&pull_request.owner)
                && repo.repository.eq_ignore_ascii_case(&pull_request.repository)
    )
}

/// Runs git with `args` in the current directory.
fn run_git(tools: &dyn Tools, args: &[&str]) -> Result<ToolOutput, ToolProblem> {
    tools.git(args).map_err(|error| match error {
        ToolError::NotInstalled => ToolProblem("git is not installed or not on PATH.".into()),
        ToolError::Other(text) => ToolProblem(format!("Could not run git: {text}")),
    })
}

/// Runs `fj` with `args`, in `dir` when given; `server` is the one `--host` names, for the message when `fj` is
/// missing.
fn run_fj(
    tools: &dyn Tools,
    dir: Option<&Path>,
    server: &str,
    args: &[&str],
) -> Result<ToolOutput, ToolProblem> {
    tools.fj(dir, args).map_err(|error| match error {
        ToolError::NotInstalled => ToolProblem(format!(
            "forgejo-cli (`fj`) is not installed or not on PATH. Install it (https://codeberg.org/forgejo-contrib/forgejo-cli#installation), run `fj -H {server} auth login`, and try again."
        )),
        ToolError::Other(text) => ToolProblem(format!("Could not run `fj`: {text}")),
    })
}

/// A failed `fj <what>` call as a message. `fj` explains itself, for example that the pull request already
/// exists, so its own error is shown; a refusal for want of a sign-in says how to sign in instead.
fn problem(what: &str, server: &str, output: &ToolOutput) -> ToolProblem {
    let text = if output.stderr.trim().is_empty() {
        &output.stdout
    } else {
        &output.stderr
    };
    let lower = text.to_lowercase();
    if lower.contains("unauthorized") || lower.contains("not logged in") {
        return ToolProblem(format!(
            "`fj` is not signed in to {server}. Run `fj -H {server} auth login` and try again."
        ));
    }
    let detail = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" / ");
    ToolProblem(format!("`fj {what}` failed: {}", shown(&detail)))
}
