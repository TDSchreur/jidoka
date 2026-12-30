//! The shared adapter suite: the same cases run against the GitHub, Azure Repos and Forgejo adapters, through
//! `Hosts`, with a scripted `gh`, `az`, `fj` and git. Only these tests script the hosts' tools. Forgejo has basic
//! support only (ADR-0055), so the cases for listing, updating and watching leave it out.

use super::*;
use crate::pr::wait::{BaseResult, BaseState, Outcome};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    time::Duration,
};

/// Answers the calls from a script and records them, as `gh <args>`, `az <args>`, `fj <args>` or `git <args>`. An error answer
/// stands for a tool that is not installed.
/// How a script answers a call; an error stands for a tool that is not installed.
type Answer = Box<dyn Fn(&str, &[&str]) -> Result<ToolOutput, String>>;

struct Script {
    answer: Answer,
    calls: RefCell<Vec<String>>,
}

impl Script {
    fn printing(stdout: String) -> Self {
        Self::answering(Ok(ToolOutput {
            code: Some(0),
            stdout,
            stderr: String::new(),
        }))
    }

    /// Answers every call with `answer`.
    fn answering(answer: Result<ToolOutput, String>) -> Self {
        Self {
            answer: Box::new(move |_, _| answer.clone()),
            calls: RefCell::new(Vec::new()),
        }
    }

    /// Answers each call with what `print` gives for it.
    fn printing_for(print: impl Fn(&str) -> String + 'static) -> Self {
        Self {
            answer: Box::new(move |call, _| {
                Ok(ToolOutput {
                    code: Some(0),
                    stdout: print(call),
                    stderr: String::new(),
                })
            }),
            calls: RefCell::new(Vec::new()),
        }
    }

    /// A tool that is not installed.
    fn missing() -> Self {
        Self::answering(Err(String::new()))
    }

    fn reply(&self, call: String, args: &[&str]) -> Result<ToolOutput, ToolError> {
        let answer = (self.answer)(&call, args);
        self.calls.borrow_mut().push(call);
        answer.map_err(|_| ToolError::NotInstalled)
    }
}

impl Tools for Script {
    fn gh(&self, dir: Option<&Path>, args: &[&str]) -> Result<ToolOutput, ToolError> {
        match dir {
            Some(dir) => self.reply(
                format!("gh (in {}) {}", dir.display(), args.join(" ")),
                args,
            ),
            None => self.reply(format!("gh {}", args.join(" ")), args),
        }
    }

    fn az(&self, args: &[&str]) -> Result<ToolOutput, ToolError> {
        self.reply(format!("az {}", args.join(" ")), args)
    }

    fn fj(&self, dir: Option<&Path>, args: &[&str]) -> Result<ToolOutput, ToolError> {
        match dir {
            Some(dir) => self.reply(
                format!("fj (in {}) {}", dir.display(), args.join(" ")),
                args,
            ),
            None => self.reply(format!("fj {}", args.join(" ")), args),
        }
    }

    fn git(&self, args: &[&str]) -> Result<ToolOutput, ToolError> {
        self.reply(format!("git {}", args.join(" ")), args)
    }
}

/// One host as the shared cases see it.
struct Case {
    url: &'static str,
    /// The one call that reads the state.
    state_call: &'static str,
    /// What the host's tool prints for a pull request in `state` from branch `feature/x` at commit
    /// `ABCD1234`; `PrState::Unknown` stands for a state the host reports that Jidoka does not know.
    print: fn(PrState) -> String,
    /// What the tool prints to stderr, and its exit status, when it is not signed in.
    signed_out: (i32, &'static str),
    signed_out_message: &'static str,
    not_installed_message: &'static str,
    /// The origin remote of the host's repository.
    remote: &'static str,
    /// The URL of a pull request in that repository, without its number.
    pr_url: &'static str,
    /// What the host's tool prints for the open pull requests of `feature/x` into `develop`, as
    /// `(number, from a fork)`.
    list: fn(&[(u64, bool)]) -> String,
    /// The one call that finds the open pull request of `feature/x`, run in the worktree `wt`.
    find_call: &'static str,
    /// What the host's tool prints when it created pull request `number`.
    created: fn(u64) -> String,
    /// The start of the one call that creates the pull request, up to its description.
    create_call: &'static str,
    /// The start of the one call that replaces the description of the pull request at `url`, up to its
    /// description.
    update_call: &'static str,
    /// What the host's tool prints for `call` while the checks of a pull request in `state` at commit
    /// `WATCH_HEAD` are watched: `checks` as `(name, bucket)`, and whether the branch conflicts with its base.
    watch: WatchPrint,
    /// The start of the call that reads the pull request in a watch.
    watch_view: &'static str,
    /// The base state the host reports for a branch without conflicts.
    clean_base: BaseState,
}

/// What a host's tool prints for a call while checks are watched; see `Case::watch`.
type WatchPrint = fn(PrState, &[(&str, &str)], bool, &str) -> String;

/// GitHub's `state` and `isDraft` for `state`; `PrState::Unknown` stands for a state Jidoka does not know.
fn github_state(state: PrState) -> (&'static str, bool) {
    match state {
        PrState::Open => ("OPEN", false),
        PrState::Draft => ("OPEN", true),
        PrState::Merged => ("MERGED", false),
        PrState::Closed => ("CLOSED", false),
        PrState::Unknown => ("WEIRD", false),
    }
}

/// Azure's `status` and `isDraft` for `state`; `PrState::Unknown` stands for a status Jidoka does not know.
fn azure_state(state: PrState) -> (&'static str, bool) {
    match state {
        PrState::Open => ("active", false),
        PrState::Draft => ("active", true),
        PrState::Merged => ("completed", false),
        PrState::Closed => ("abandoned", false),
        PrState::Unknown => ("weird", false),
    }
}

fn github() -> Case {
    Case {
        url: "https://github.com/o/r/pull/7",
        state_call: "gh pr view https://github.com/o/r/pull/7 --json state,isDraft",
        print: |state| {
            let (state, draft) = github_state(state);
            json!({"state": state, "isDraft": draft, "headRefOid": "ABCD1234", "headRefName": "feature/x"})
                .to_string()
        },
        signed_out: (
            4,
            "To get started with GitHub CLI, please run:  gh auth login",
        ),
        signed_out_message: "The GitHub CLI is not signed in. Run `gh auth login` and try again.",
        not_installed_message: "The GitHub CLI (`gh`) is not installed or not on PATH. Install it from https://cli.github.com, run `gh auth login`, and try again.",
        remote: "https://github.com/o/r.git",
        pr_url: "https://github.com/o/r/pull/",
        list: |prs| {
            let items: Vec<_> = prs
                .iter()
                .map(|(number, fork)| {
                    json!({
                        "url": format!("https://github.com/o/r/pull/{number}"),
                        "baseRefName": "develop",
                        "isCrossRepository": fork
                    })
                })
                .collect();
            json!(items).to_string()
        },
        find_call: "gh (in wt) pr list --head feature/x --state open --json url,baseRefName,isCrossRepository",
        created: |number| {
            format!(
                "Creating pull request for feature/x into develop\n\nhttps://github.com/o/r/pull/{number}\n"
            )
        },
        create_call: "gh (in wt) pr create --base develop --head feature/x --title Add the thing --body-file ",
        update_call: "gh api --method PATCH --hostname github.com repos/o/r/pulls/7 --field body=@",
        watch: |state, checks, conflicts, call| {
            if call.starts_with("gh pr checks") {
                let items: Vec<_> = checks
                    .iter()
                    .map(|(name, bucket)| {
                        json!({"name": name, "bucket": bucket, "state": "X", "link": "https://github.com/o/r/actions/runs/1/job/2"})
                    })
                    .collect();
                return json!(items).to_string();
            }
            let (state, draft) = github_state(state);
            let merge = if conflicts { "DIRTY" } else { "CLEAN" };
            json!({"state": state, "isDraft": draft, "headRefOid": WATCH_HEAD, "mergeStateStatus": merge})
                .to_string()
        },
        watch_view: "gh pr view",
        clean_base: BaseState::UpToDate,
    }
}

fn azure() -> Case {
    Case {
        url: "https://dev.azure.com/org/Proj/_git/Repo/pullrequest/535",
        state_call: "az repos pr show --id 535 --organization https://dev.azure.com/org --output json --detect false",
        print: |state| {
            let (status, draft) = azure_state(state);
            json!({
                "pullRequestId": 535,
                "status": status,
                "isDraft": draft,
                "repository": {"name": "Repo", "project": {"name": "Proj"}},
                "forkSource": null,
                "sourceRefName": "refs/heads/feature/x",
                "lastMergeSourceCommit": {"commitId": "ABCD1234"}
            })
            .to_string()
        },
        signed_out: (
            1,
            "ERROR: Please run 'az login' to setup account. secret-token-123",
        ),
        signed_out_message: "Azure CLI could not read the pull request; check Azure authentication with az login or az devops login.",
        not_installed_message: "Azure CLI (`az`) is not installed; install it and the azure-devops extension.",
        remote: "https://dev.azure.com/org/Proj/_git/Repo",
        pr_url: "https://dev.azure.com/org/Proj/_git/Repo/pullrequest/",
        list: |prs| {
            let items: Vec<_> = prs
                .iter()
                .map(|(number, fork)| {
                    json!({
                        "pullRequestId": number,
                        "targetRefName": "refs/heads/develop",
                        "forkSource": if *fork { json!({"name": "refs/heads/feature/x"}) } else { json!(null) }
                    })
                })
                .collect();
            json!(items).to_string()
        },
        find_call: "az repos pr list --organization https://dev.azure.com/org --project Proj --repository Repo --source-branch feature/x --status active --output json --detect false",
        created: |number| json!({"pullRequestId": number}).to_string(),
        create_call: "az repos pr create --organization https://dev.azure.com/org --project Proj --repository Repo --source-branch feature/x --target-branch develop --title=Add the thing --description @",
        update_call: "az repos pr update --id 535 --organization https://dev.azure.com/org --description @",
        watch: |state, checks, conflicts, call| {
            let mut azure = AzureWatch::new(checks);
            azure.status = azure_state(state);
            azure.merge_status = if conflicts { "conflicts" } else { "succeeded" };
            azure.print(call)
        },
        watch_view: "az repos pr show",
        // A merge that succeeds does not prove that the branch is up to date.
        clean_base: BaseState::Unknown,
    }
}

/// `fj pr view` of pull request 7 in `state`, from `head` into `develop`, as `fj` 0.7 prints it to a pipe:
/// English, without colours, with `-` as the dash. `PrState::Unknown` stands for a state Jidoka does not know.
fn forgejo_view(state: PrState, head: &str) -> String {
    let state = match state {
        PrState::Open => "Open",
        PrState::Draft => "Draft",
        PrState::Merged => "Merged",
        PrState::Closed => "Closed",
        PrState::Unknown => "Weird",
    };
    format!(
        "By the way, add the thing #7\nBy alice - {state} - +12 -3\nFrom `{head}` into `develop`\n\nThe body.\n\n0 comments\n"
    )
}

fn forgejo() -> Case {
    Case {
        url: "https://codeberg.org/acme/platform/pulls/7",
        state_call: "fj --host=codeberg.org pr view acme/platform#7",
        print: |state| forgejo_view(state, "feature/x"),
        signed_out: (1, "Error: 401 Unauthorized: token is required"),
        signed_out_message: "`fj` is not signed in to codeberg.org. Run `fj -H codeberg.org auth login` and try again.",
        not_installed_message: "forgejo-cli (`fj`) is not installed or not on PATH. Install it (https://codeberg.org/forgejo-contrib/forgejo-cli#installation), run `fj -H codeberg.org auth login`, and try again.",
        remote: "git@codeberg.org:acme/platform.git",
        pr_url: "https://codeberg.org/acme/platform/pulls/",
        list: |_| unreachable!("Forgejo lists no pull requests (ADR-0055)"),
        find_call: "",
        created: |number| format!("created pull request #{number}: Add the thing\n"),
        create_call: "fj (in wt) --host=codeberg.org pr create --repo acme/platform --base develop --head feature/x --body-file ",
        update_call: "",
        watch: |_, _, _, _| unreachable!("Forgejo is not watched (ADR-0055)"),
        watch_view: "",
        clean_base: BaseState::Unknown,
    }
}

/// What `az` prints while the checks of Azure pull request 535 at `WATCH_HEAD` are watched.
struct AzureWatch {
    status: (&'static str, bool),
    merge_status: &'static str,
    target_repository: &'static str,
    fork_source: Value,
    source_ref: &'static str,
    calculated_source: &'static str,
    refs: Value,
    policies: Value,
    iterations: Value,
    iteration_statuses: Value,
    statuses: Value,
    builds: Value,
}

impl AzureWatch {
    /// An active pull request without policies, whose current iteration has `checks` as statuses.
    fn new(checks: &[(&str, &str)]) -> Self {
        let statuses: Vec<_> = checks
            .iter()
            .enumerate()
            .map(|(index, (name, bucket))| {
                let state = match *bucket {
                    "pass" => "succeeded",
                    "fail" => "failed",
                    "cancel" => "canceled",
                    "skipping" => "notApplicable",
                    _ => "pending",
                };
                json!({"id": index + 1, "iterationId": 1, "state": state, "context": {"name": name}})
            })
            .collect();
        Self {
            status: ("active", false),
            merge_status: "succeeded",
            target_repository: AZURE_TARGET_REPOSITORY,
            fork_source: Value::Null,
            source_ref: "refs/heads/feature/x",
            calculated_source: WATCH_HEAD,
            refs: json!([{"name": "refs/heads/feature/x", "objectId": WATCH_HEAD}]),
            policies: json!([]),
            iterations: json!({"value": [{"id": 1, "createdDate": "2026-01-01T00:00:00Z", "sourceRefCommit": {"commitId": WATCH_HEAD}}]}),
            iteration_statuses: json!({"value": statuses}),
            statuses: json!({"value": []}),
            builds: json!({"value": []}),
        }
    }

    fn with_fork(mut self) -> Self {
        self.fork_source = json!({
            "name": "refs/heads/feature/x",
            "objectId": MOVED_HEAD,
            "repository": {
                "id": AZURE_FORK_REPOSITORY,
                "name": "ForkRepo",
                "project": {"id": AZURE_FORK_PROJECT, "name": "ForkProj"}
            }
        });
        self
    }

    fn print(&self, call: &str) -> String {
        let value = if call.starts_with("az repos pr show") {
            json!({
                "pullRequestId": 535,
                "status": self.status.0,
                "isDraft": self.status.1,
                "mergeStatus": self.merge_status,
                "repository": {"id": self.target_repository, "name": "Repo", "project": {"id": AZURE_TARGET_PROJECT, "name": "Proj"}},
                "forkSource": self.fork_source,
                "sourceRefName": self.source_ref,
                "targetRefName": "refs/heads/develop",
                "lastMergeSourceCommit": {"commitId": self.calculated_source},
                "lastMergeCommit": {"commitId": "merge123"}
            })
        } else if call.starts_with("az repos ref list") {
            self.refs.clone()
        } else if call.starts_with("az repos pr policy list") {
            self.policies.clone()
        } else if call.contains(" pullRequestIterations ") {
            self.iterations.clone()
        } else if call.contains(" pullRequestIterationStatuses ") {
            self.iteration_statuses.clone()
        } else if call.contains(" pullRequestStatuses ") {
            self.statuses.clone()
        } else if call.contains("--area build --resource builds ") {
            self.builds.clone()
        } else {
            panic!("unexpected call {call}")
        };
        value.to_string()
    }
}

const KNOWN: [PrState; 4] = [
    PrState::Open,
    PrState::Draft,
    PrState::Merged,
    PrState::Closed,
];

#[test]
fn every_host_reads_open_draft_merged_and_closed_in_one_call() {
    for case in [github(), azure(), forgejo()] {
        for state in KNOWN {
            let tools = Script::printing((case.print)(state));
            assert_eq!(
                Hosts::new(&tools).state(case.url),
                Ok(state),
                "{}",
                case.url
            );
            assert_eq!(*tools.calls.borrow(), [case.state_call]);
        }
    }
}

#[test]
fn both_hosts_read_the_head_with_its_state_in_one_call() {
    for case in [github(), azure()] {
        for state in KNOWN {
            let tools = Script::printing((case.print)(state));
            let head = Hosts::new(&tools).head(case.url).unwrap();
            let expected = Head {
                state,
                commit: "abcd1234".into(),
                branch: "feature/x".into(),
            };
            assert_eq!(head, expected, "{}", case.url);
            assert_eq!(tools.calls.borrow().len(), 1, "{}", case.url);
        }
    }
}

#[test]
fn a_state_the_host_reports_but_jidoka_does_not_know_is_a_problem() {
    for case in [github(), azure(), forgejo()] {
        let tools = Script::printing((case.print)(PrState::Unknown));
        let ToolProblem(message) = Hosts::new(&tools).state(case.url).unwrap_err();
        assert!(message.contains("unknown pull request"), "{message}");
        assert!(Hosts::new(&tools).head(case.url).is_err(), "{}", case.url);
    }
}

#[test]
fn a_signed_out_tool_says_how_to_sign_in_without_echoing_its_output() {
    for case in [github(), azure(), forgejo()] {
        let (code, stderr) = case.signed_out;
        let tools = Script::answering(Ok(ToolOutput {
            code: Some(code),
            stdout: String::new(),
            stderr: stderr.into(),
        }));
        let problem = Hosts::new(&tools).state(case.url).unwrap_err();
        assert_eq!(problem.0, case.signed_out_message);
    }
}

#[test]
fn a_missing_tool_says_how_to_install_it() {
    for case in [github(), azure(), forgejo()] {
        let tools = Script::missing();
        let problem = Hosts::new(&tools).head(case.url).unwrap_err();
        assert_eq!(problem.0, case.not_installed_message);
    }
}

#[test]
fn only_http_links_to_github_azure_or_forgejo_pull_requests_reach_a_tool() {
    for url in [
        "--repo=evil",
        "file:///tmp/pull/7",
        "https://example.com/o/r/issues/7",
        "https://codeberg.org/--repo=x/platform/pulls/7",
        "https://user@codeberg.org/acme/platform/pulls/7",
        "https://codeberg.org/platform/pulls/7",
        // A host or path `fj` could read as an option, or that is not a plain name.
        "https://-x/acme/platform/pulls/7",
        "https://-H/acme/platform/pulls/7",
        "https://code%62erg.org/acme/platform/pulls/7",
        "https://codeberg.org/acme/pl%61tform/pulls/7",
        "https://codeberg.org/-forgejo/acme/platform/pulls/7",
        "https://codeberg.org/a\\b/acme/platform/pulls/7",
        "https://codeberg.org/acme/plat\u{7}form/pulls/7",
    ] {
        let tools = Script::missing();
        assert!(Hosts::new(&tools).state(url).is_err(), "{url}");
        assert!(tools.calls.borrow().is_empty(), "{url}");
    }
}

/// The host a remote belongs to, as `detect_host` reads it, and the repository its host's parser finds: owner
/// or organization, then project (a Forgejo repository's server), then repository.
fn remote_of(remote: &str) -> (&'static str, Option<(String, String, String)>) {
    let origin =
        detect_host(&|args| (args == ["remote", "get-url", "origin"]).then(|| remote.to_string()))
            .unwrap();
    match origin.host {
        Host::GitHub => (
            "github",
            GitHubRepo::from_remote(remote)
                .map(|repo| (repo.owner, String::new(), repo.repository)),
        ),
        Host::Azure(repo) => (
            "azure",
            Some((repo.organization, repo.project, repo.repository)),
        ),
        Host::Forgejo(repo) => ("forgejo", Some((repo.owner, repo.server, repo.repository))),
        Host::Unknown => ("unknown", None),
    }
}

/// The Forgejo repository `remote` names with `jidoka.prProvider` and `jidoka.forgejoUrl` set as given; `None`
/// when it is another host.
fn configured(
    remote: &str,
    provider: &str,
    server: Option<&str>,
) -> Result<Option<ForgejoRepo>, ToolProblem> {
    detect_host(&|args| match args {
        ["remote", "get-url", "origin"] => Some(remote.to_string()),
        ["config", "--get", "jidoka.prProvider"] => Some(provider.to_string()),
        ["config", "--get", "jidoka.forgejoUrl"] => server.map(str::to_string),
        _ => None,
    })
    .map(|origin| match origin.host {
        Host::Forgejo(repo) => Some(repo),
        _ => None,
    })
}

#[test]
fn codeberg_is_forgejo_in_every_remote_spelling_without_a_setting() {
    let codeberg = Some(("acme".into(), "codeberg.org".into(), "platform".into()));
    for remote in [
        "https://codeberg.org/acme/platform",
        "http://codeberg.org/acme/platform.git",
        "https://user:pw@Codeberg.org/acme/platform.git/",
        "git@codeberg.org:acme/platform.git",
        "ssh://git@codeberg.org/acme/platform.git",
        "ssh://git@codeberg.org:2222/acme/platform",
        "https://codeberg.org:443/acme/platform",
    ] {
        assert_eq!(remote_of(remote), ("forgejo", codeberg.clone()), "{remote}");
    }
}

#[test]
fn the_forgejo_provider_setting_makes_any_server_forgejo() {
    let repo = |host: &str, server: &str| ForgejoRepo {
        host: host.into(),
        server: server.into(),
        owner: "acme".into(),
        repository: "platform".into(),
    };
    for remote in [
        "https://git.example.org/acme/platform.git",
        "http://git.example.org:3000/acme/platform",
        "git@git.example.org:acme/platform.git",
        "ssh://git@git.example.org:2222/acme/platform.git",
    ] {
        assert_eq!(
            configured(remote, "forgejo", None),
            Ok(Some(repo("git.example.org", "git.example.org"))),
            "{remote}"
        );
    }
    // The web address differs from origin's host, for example behind an SSH alias.
    let host = configured(
        "forge:acme/platform.git",
        "forgejo",
        Some("https://Git.Example.org/forgejo/"),
    );
    assert_eq!(
        host,
        Ok(Some(repo(
            "git.example.org",
            "https://Git.Example.org/forgejo"
        )))
    );
}

#[test]
fn a_forgejo_origin_without_one_repository_or_a_bad_address_says_what_to_fix() {
    for remote in [
        "https://git.example.org/acme",
        "https://-x/acme/platform",
        "git@-oProxyCommand=x:acme/platform.git",
        "https://git.example.org/-acme/platform",
        "https://git.example.org/acme/pl%61tform",
        "https://git.example.org/acme/plat\u{7}form",
    ] {
        let problem = configured(remote, "forgejo", None).unwrap_err();
        assert!(
            problem.0.contains("owner and repository"),
            "{remote}: {}",
            problem.0
        );
    }
    for server in [
        "git.example.org",
        "https://user:pw@git.example.org",
        "https://",
        "https://-x",
        "https://git.example.org/-forgejo",
        "https://git.example.org/forge%6Ao",
        "https://git.example.org\\forgejo",
        "https://git.example.org/forgejo\u{7}",
    ] {
        let problem = configured(
            "https://git.example.org/acme/platform",
            "forgejo",
            Some(server),
        )
        .unwrap_err();
        assert!(
            problem.0.contains("jidoka.forgejoUrl"),
            "{server}: {}",
            problem.0
        );
    }
    let problem = configured("https://git.example.org/acme/platform", "gitea", None).unwrap_err();
    assert_eq!(
        problem.0,
        "Unknown jidoka.prProvider; choose github, azure or forgejo."
    );
}

#[test]
fn an_unknown_origin_names_the_settings_for_github_enterprise_and_forgejo() {
    let origin = detect_host(&|args| {
        (args == ["remote", "get-url", "origin"]).then(|| "https://git.example.org/acme/app".into())
    })
    .unwrap();
    assert!(matches!(origin.host, Host::Unknown));
    let problem = Hosts::new(Script::missing())
        .check_new(
            &origin,
            &NewPr {
                branch: "feature/x",
                base: "develop",
                title: "t",
                body_file: Path::new("body.md"),
            },
        )
        .unwrap_err();
    assert!(
        problem.0.contains("jidoka.prProvider github"),
        "{}",
        problem.0
    );
    assert!(
        problem.0.contains("jidoka.prProvider forgejo"),
        "{}",
        problem.0
    );
}

#[test]
fn both_hosts_read_their_repository_from_every_remote_spelling() {
    let github = Some(("acme".into(), String::new(), "platform".into()));
    for remote in [
        "https://github.com/acme/platform",
        "https://github.com/acme/platform.git",
        "https://user@github.com/acme/platform.git/",
        "git@github.com:acme/platform.git",
        "ssh://git@github.com/acme/platform.git",
        "ssh://git@github.com:22/acme/platform",
        "https://github.com:8443/acme/platform",
    ] {
        assert_eq!(remote_of(remote), ("github", github.clone()), "{remote}");
    }
    let azure = Some(("org".into(), "My Project".into(), "platform".into()));
    for remote in [
        "https://dev.azure.com/org/My%20Project/_git/platform",
        "https://org@dev.azure.com/org/My%20Project/_git/platform/",
        "git@ssh.dev.azure.com:v3/org/My%20Project/platform",
        "ssh://git@ssh.dev.azure.com/v3/org/My%20Project/platform",
        "ssh://git@ssh.dev.azure.com:22/v3/org/My%20Project/platform",
        "https://org.visualstudio.com/My%20Project/_git/platform",
        "https://org.visualstudio.com/DefaultCollection/My%20Project/_git/platform",
    ] {
        assert_eq!(remote_of(remote), ("azure", azure.clone()), "{remote}");
    }
}

#[test]
fn remote_host_drops_user_and_port_and_ignores_local_paths() {
    for (remote, host) in [
        ("https://user:pw@GitHub.com/acme/platform", "github.com"),
        (
            "ssh://git@acme.ghe.com:2222/acme/platform.git",
            "acme.ghe.com",
        ),
        (
            "git@github.example.com:acme/platform.git",
            "github.example.com",
        ),
    ] {
        assert_eq!(remote_host(remote).as_deref(), Some(host), "{remote}");
    }
    for remote in [r"C:\git\platform", "/srv/git/platform.git", "platform"] {
        assert_eq!(remote_host(remote), None, "{remote}");
    }
}

#[test]
fn a_remote_of_another_host_belongs_to_neither() {
    for remote in [
        "https://gitlab.com/acme/platform",
        "git@gitlab.com:acme/platform.git",
        "https://github.example.com/acme/platform",
        "git://github.com/acme/platform.git",
        "file://github.com/acme/platform",
        "/srv/git/platform.git",
        r"C:\git\platform",
    ] {
        assert_eq!(remote_of(remote), ("unknown", None), "{remote}");
        assert!(GitHubRepo::from_remote(remote).is_none(), "{remote}");
        assert!(
            AzureRepo::from_remote(remote).unwrap().is_none(),
            "{remote}"
        );
    }
}

#[test]
fn a_host_remote_that_names_no_single_repository_has_none() {
    // GitHub Enterprise and partial github.com paths are left to `jidoka.prProvider` and give no repository.
    for remote in [
        "https://github.com/acme",
        "https://github.com/acme/platform/extra",
    ] {
        assert!(GitHubRepo::from_remote(remote).is_none(), "{remote}");
    }
    for remote in [
        "https://dev.azure.com/org/project/platform",
        "https://org.visualstudio.com/project/platform",
    ] {
        assert!(AzureRepo::from_remote(remote).is_err(), "{remote}");
    }
}

/// The origin of the host's repository, as `detect_host` reads it.
fn origin(case: &Case) -> Origin {
    detect_host(&|args| (args == ["remote", "get-url", "origin"]).then(|| case.remote.to_string()))
        .unwrap()
}

#[test]
fn both_hosts_find_the_open_pull_request_of_a_branch_but_not_one_from_a_fork() {
    for case in [github(), azure()] {
        let origin = origin(&case);
        let tools = Script::printing((case.list)(&[(6, true), (7, false)]));
        let found = Hosts::new(&tools)
            .find_open(Path::new("wt"), &origin, "feature/x")
            .unwrap();
        let expected = OpenPr {
            url: format!("{}7", case.pr_url),
            base: Some("develop".into()),
        };
        assert_eq!(found, Some(expected), "{}", case.remote);
        assert_eq!(*tools.calls.borrow(), [case.find_call]);

        let tools = Script::printing((case.list)(&[(6, true)]));
        let found = Hosts::new(&tools)
            .find_open(Path::new("wt"), &origin, "feature/x")
            .unwrap();
        assert_eq!(found, None, "{}", case.remote);
    }
}

#[test]
fn every_host_reads_a_recorded_pull_request_with_its_base_and_whether_it_comes_from_origin() {
    // An open pull request from `feature/x` into `develop`, in origin's repository or in a fork.
    let github_print: fn(bool) -> String = |fork| {
        let owner = if fork { "someone" } else { "O" };
        json!({
            "state": "OPEN",
            "isDraft": false,
            "headRefName": "feature/x",
            "baseRefName": "develop",
            "headRepository": {"name": "R"},
            "headRepositoryOwner": {"login": owner}
        })
        .to_string()
    };
    let azure_print: fn(bool) -> String = |fork| {
        let fork_source = if fork {
            json!({
                "name": "refs/heads/feature/x",
                "repository": {"name": "Repo", "project": {"name": "Forks"}}
            })
        } else {
            json!(null)
        };
        json!({
            "pullRequestId": 535,
            "status": "active",
            "isDraft": false,
            "repository": {"name": "Repo", "project": {"name": "Proj"}},
            "forkSource": fork_source,
            "sourceRefName": "refs/heads/feature/x",
            "targetRefName": "refs/heads/develop"
        })
        .to_string()
    };
    let forgejo_print: fn(bool) -> String = |fork| {
        let head = if fork {
            "someone/platform:feature/x"
        } else {
            "feature/x"
        };
        forgejo_view(PrState::Open, head)
    };
    for (case, print) in [
        (github(), github_print),
        (azure(), azure_print),
        (forgejo(), forgejo_print),
    ] {
        for fork in [false, true] {
            let tools = Script::printing(print(fork));
            let recorded = Hosts::new(&tools).recorded(&origin(&case), case.url);
            let expected = RecordedPr {
                state: PrState::Open,
                branch: "feature/x".into(),
                base: "develop".into(),
                from_origin: !fork,
            };
            assert_eq!(recorded, Ok(expected), "{} from a fork: {fork}", case.url);
            assert_eq!(tools.calls.borrow().len(), 1, "{}", case.url);
        }
    }
}

#[test]
fn every_host_creates_a_pull_request_and_returns_its_url() {
    let dir = tempfile::tempdir().unwrap();
    let body = dir.path().join("body.md");
    std::fs::write(&body, "Body text").unwrap();
    let pr = NewPr {
        branch: "feature/x",
        base: "develop",
        title: "Add the thing",
        body_file: &body,
    };
    for case in [github(), azure(), forgejo()] {
        let origin = origin(&case);
        let tools = Script::printing((case.created)(8));
        let hosts = Hosts::new(&tools);
        assert_eq!(hosts.check_new(&origin, &pr), Ok(()), "{}", case.remote);
        let url = hosts.create(Path::new("wt"), &origin, &pr);
        assert_eq!(url, Ok(format!("{}8", case.pr_url)));
        let calls = tools.calls.borrow();
        assert_eq!(calls.len(), 1, "{}", case.remote);
        assert!(calls[0].starts_with(case.create_call), "{}", calls[0]);
    }
}

/// A scripted `fj` and git for Forgejo pull request 7 from `feature/x`: `fj pr view` prints `view`, the current
/// directory's origin is `origin` (none when `None`), no git setting is set, and `git ls-remote` gives `ls_remote`.
fn forgejo_head_tools(view: String, origin: Option<&'static str>, ls_remote: ToolOutput) -> Script {
    let output = |code, stdout: &str| ToolOutput {
        code: Some(code),
        stdout: stdout.into(),
        stderr: String::new(),
    };
    Script {
        answer: Box::new(move |call, _| {
            Ok(if call.starts_with("git ls-remote ") {
                ls_remote.clone()
            } else if call == "git remote get-url origin" {
                origin.map_or_else(|| output(2, ""), |origin| output(0, origin))
            } else if call.starts_with("git ") {
                output(1, "")
            } else {
                output(0, &view)
            })
        }),
        calls: RefCell::new(Vec::new()),
    }
}

/// What `git ls-remote` prints for pull request 7 at commit `ABCD1234…`.
fn forgejo_ls_remote() -> ToolOutput {
    ToolOutput {
        code: Some(0),
        stdout: "ABCD1234ABCD1234ABCD1234ABCD1234ABCD1234\trefs/pull/7/head\n".into(),
        stderr: String::new(),
    }
}

#[test]
fn forgejo_reads_the_head_commit_from_the_servers_pull_request_reference() {
    let case = forgejo();
    for state in KNOWN {
        let tools = forgejo_head_tools(forgejo_view(state, "feature/x"), None, forgejo_ls_remote());
        let head = Hosts::new(&tools).head(case.url).unwrap();
        let expected = Head {
            state,
            commit: "abcd1234abcd1234abcd1234abcd1234abcd1234".into(),
            branch: "feature/x".into(),
        };
        assert_eq!(head, expected);
        assert_eq!(
            *tools.calls.borrow(),
            [
                case.state_call,
                "git remote get-url origin",
                "git ls-remote -- https://codeberg.org/acme/platform.git refs/pull/7/head"
            ]
        );
    }
    // A server without the reference, or one git cannot reach, gives no head.
    let empty = ToolOutput {
        stdout: String::new(),
        ..forgejo_ls_remote()
    };
    let tools = forgejo_head_tools(forgejo_view(PrState::Open, "feature/x"), None, empty);
    let problem = Hosts::new(&tools).head(case.url).unwrap_err();
    assert!(problem.0.contains("refs/pull/7/head"), "{}", problem.0);
    let unreachable = ToolOutput {
        code: Some(128),
        stdout: String::new(),
        stderr:
            "fatal: could not read Username for 'https://codeberg.org': terminal prompts disabled"
                .into(),
    };
    let tools = forgejo_head_tools(forgejo_view(PrState::Open, "feature/x"), None, unreachable);
    let problem = Hosts::new(&tools).head(case.url).unwrap_err();
    assert!(problem.0.contains("git credentials"), "{}", problem.0);
    // A repository reached over ssh is told how to let git use ssh for the server.
    assert!(
        problem.0.contains(
            "`git config --global url.git@codeberg.org:.insteadOf https://codeberg.org/`"
        ),
        "{}",
        problem.0
    );
}

#[test]
fn forgejo_reads_the_head_commit_from_origin_when_origin_is_the_pull_requests_repository() {
    let case = forgejo();
    let view = || forgejo_view(PrState::Open, "feature/x");
    // Origin over ssh, in another spelling of the same names, is asked itself.
    let tools = forgejo_head_tools(
        view(),
        Some("ssh://git@Codeberg.org/Acme/platform.git"),
        forgejo_ls_remote(),
    );
    let head = Hosts::new(&tools).head(case.url).unwrap();
    assert_eq!(head.commit, "abcd1234abcd1234abcd1234abcd1234abcd1234");
    assert_eq!(
        tools.calls.borrow().last().map(String::as_str),
        Some("git ls-remote origin refs/pull/7/head")
    );
    // Origin of another repository or server is not: git asks the pull request's own address.
    for other in [
        "git@codeberg.org:acme/website.git",
        "git@codeberg.org:someone/platform.git",
        "https://github.com/acme/platform.git",
    ] {
        let tools = forgejo_head_tools(view(), Some(other), forgejo_ls_remote());
        Hosts::new(&tools).head(case.url).unwrap();
        assert_eq!(
            tools.calls.borrow().last().map(String::as_str),
            Some("git ls-remote -- https://codeberg.org/acme/platform.git refs/pull/7/head"),
            "{other}"
        );
    }
}

#[test]
fn forgejo_reads_the_state_without_the_branches_but_the_head_needs_them() {
    let case = forgejo();
    let view = "Add the thing #7\nBy alice - Merged - +12 -3\n\nThe body.\n".to_string();
    let tools = forgejo_head_tools(view, None, forgejo_ls_remote());
    let hosts = Hosts::new(&tools);
    assert_eq!(hosts.state(case.url), Ok(PrState::Merged));
    for problem in [
        hosts.head(case.url).unwrap_err(),
        hosts.recorded(&origin(&case), case.url).unwrap_err(),
    ] {
        assert!(
            problem
                .0
                .starts_with("`fj pr view` did not print the branches of the pull request"),
            "{}",
            problem.0
        );
    }
}

#[test]
fn a_forgejo_pull_request_on_its_own_server_is_opened_and_read_there() {
    let dir = tempfile::tempdir().unwrap();
    let body = dir.path().join("body.md");
    std::fs::write(&body, "Body text").unwrap();
    // A title that starts with a dash stays the title.
    let pr = NewPr {
        branch: "feature/x",
        base: "develop",
        title: "-v is the verbose flag",
        body_file: &body,
    };
    let origin = detect_host(&|args| match args {
        ["remote", "get-url", "origin"] => Some("forge:acme/platform.git".into()),
        ["config", "--get", "jidoka.prProvider"] => Some("forgejo".into()),
        ["config", "--get", "jidoka.forgejoUrl"] => Some("http://git.example.org/forgejo".into()),
        _ => None,
    })
    .unwrap();
    let tools = Script::printing("created pull request #12: -v is the verbose flag\n".into());
    let url = Hosts::new(&tools)
        .create(Path::new("wt"), &origin, &pr)
        .unwrap();
    assert_eq!(url, "http://git.example.org/forgejo/acme/platform/pulls/12");
    let call = tools.calls.borrow()[0].clone();
    assert!(
        call.starts_with(
            "fj (in wt) --host=http://git.example.org/forgejo pr create --repo acme/platform "
        ) && call.ends_with(" -- -v is the verbose flag"),
        "{call}"
    );

    // Its address, also a link to one of its pages, leads back to the same server.
    let tools = Script::printing(forgejo_view(PrState::Merged, "feature/x"));
    let state = Hosts::new(&tools).state(&format!("{url}/files"));
    assert_eq!(state, Ok(PrState::Merged));
    assert_eq!(
        *tools.calls.borrow(),
        ["fj --host=http://git.example.org/forgejo pr view acme/platform#12"]
    );
}

#[test]
fn forgejo_shows_why_it_did_not_open_a_pull_request_and_finds_none_by_hand() {
    let origin = origin(&forgejo());
    let pr = NewPr {
        branch: "feature/x",
        base: "develop",
        title: "Add the thing",
        body_file: Path::new("body.md"),
    };
    let tools = Script::answering(Ok(ToolOutput {
        code: Some(1),
        stdout: String::new(),
        stderr: "Error: pull request already exists for these targets [id: 7, issue_id: 9, head_repo_id: 3, base_repo_id: 3, head_branch: feature/x, base_branch: develop]\n".into(),
    }));
    let hosts = Hosts::new(&tools);
    let problem = hosts.create(Path::new("wt"), &origin, &pr).unwrap_err();
    assert!(
        problem
            .0
            .starts_with("`fj pr create` failed: Error: pull request already exists"),
        "{}",
        problem.0
    );
    // `fj` cannot list a branch's pull requests, so none is looked for (ADR-0055).
    let found = hosts.find_open(Path::new("wt"), &origin, "feature/x");
    assert_eq!(found, Ok(None));
    assert_eq!(tools.calls.borrow().len(), 1);
}

#[test]
fn forgejo_refuses_what_its_basic_support_leaves_out() {
    let case = forgejo();
    let tools = Script::missing();
    let hosts = Hosts::new(&tools);
    let updated = hosts.update_body(&origin(&case), case.url, Path::new("body.md"));
    let problem = updated.unwrap_err();
    assert!(
        problem
            .0
            .contains("not supported on Forgejo yet (ADR-0055)"),
        "{}",
        problem.0
    );
    // `jidoka pr wait` says there is no CI to wait for, and the CI gate skips it for that reason.
    let watched = hosts.watch(
        case.url,
        &Options::default(),
        &ImmediateClock,
        &mut |_| {},
        &mut |_| {},
    );
    let problem = watched.unwrap_err();
    assert!(
        problem
            .0
            .starts_with("CI is not supported on Forgejo (ADR-0055)"),
        "{}",
        problem.0
    );
    assert_eq!(
        unsupported_ci(case.url),
        Some("CI is not supported on Forgejo")
    );
    for url in [github().url, azure().url, "not a url"] {
        assert_eq!(unsupported_ci(url), None, "{url}");
    }
    assert!(tools.calls.borrow().is_empty());
}

#[test]
fn both_hosts_replace_the_description_of_an_open_pull_request_and_keep_its_title() {
    let dir = tempfile::tempdir().unwrap();
    let body = dir.path().join("body.md");
    std::fs::write(&body, "Body text").unwrap();
    for case in [github(), azure()] {
        let origin = origin(&case);
        // What `gh api` prints is ignored; `az` prints the updated pull request.
        let tools = Script::printing((case.print)(PrState::Open));
        let hosts = Hosts::new(&tools);
        assert_eq!(hosts.check_body(&origin, &body), Ok(()), "{}", case.remote);
        let updated = hosts.update_body(&origin, case.url, &body);
        assert_eq!(updated, Ok(()), "{}", case.remote);
        let calls = tools.calls.borrow();
        assert_eq!(calls.len(), 1, "{}", case.remote);
        assert!(calls[0].starts_with(case.update_call), "{}", calls[0]);
        assert!(
            calls[0].contains(&body.display().to_string()),
            "{}",
            calls[0]
        );
        assert!(!calls[0].contains("title"), "{}", calls[0]);
    }
    // A GitHub Enterprise pull request is updated on its own host, also from a link to one of its pages.
    let tools = Script::printing("{}".into());
    let updated = Hosts::new(&tools).update_body(
        &origin(&github()),
        "https://ghe.example.com/o/r/pull/7/files",
        &body,
    );
    assert_eq!(updated, Ok(()));
    let call = tools.calls.borrow()[0].clone();
    assert!(
        call.starts_with(
            "gh api --method PATCH --hostname ghe.example.com repos/o/r/pulls/7 --field body=@"
        ),
        "{call}"
    );
    // Azure's limit on the description is checked before anything is pushed.
    std::fs::write(&body, "x".repeat(4001)).unwrap();
    let tools = Script::missing();
    let problem = Hosts::new(&tools).check_body(&origin(&azure()), &body);
    assert!(problem.is_err_and(|problem| problem.0.contains("at most 4000")));
}

/// A script for answering a review comment: `print` gives each call's output, or the error output of a call that
/// fails. The JSON body `az` reads from `--in-file` is kept in `bodies`, as the file is gone after the call.
fn answering(
    print: impl Fn(&str) -> Result<String, String> + 'static,
) -> (Script, std::rc::Rc<RefCell<Vec<Value>>>) {
    let bodies = std::rc::Rc::new(RefCell::new(Vec::new()));
    let kept = bodies.clone();
    let script = Script {
        answer: Box::new(move |call, args| {
            if let Some(at) = args.iter().position(|arg| *arg == "--in-file") {
                let text = std::fs::read_to_string(args[at + 1]).unwrap();
                kept.borrow_mut().push(serde_json::from_str(&text).unwrap());
            }
            Ok(match print(call) {
                Ok(stdout) => success(stdout),
                Err(stderr) => ToolOutput {
                    code: Some(1),
                    stdout: String::new(),
                    stderr,
                },
            })
        }),
        calls: RefCell::new(Vec::new()),
    };
    (script, bodies)
}

const REPLY: &str = "Fixed in abc1234: Rename it";

/// GitHub's review threads: `T1` holds comment 5 on the first page, `T2` comments 10 and 11 on the second. Replies
/// succeed unless `reply_fails`.
fn github_threads(reply_fails: bool) -> Script {
    answering(move |call| {
        if call.contains("reviewThreads") {
            let (thread, comments, next) = if call.contains("cursor=c1") {
                ("T2", json!([{"databaseId": 10}, {"databaseId": 11}]), false)
            } else {
                ("T1", json!([{"databaseId": 5}]), true)
            };
            return Ok(
                json!({"data": {"repository": {"pullRequest": {"reviewThreads": {
                    "pageInfo": {"hasNextPage": next, "endCursor": "c1"},
                    "nodes": [{"id": thread, "comments": {"nodes": comments}}]
                }}}}})
                .to_string(),
            );
        }
        if call.contains("addPullRequestReviewThreadReply") {
            if reply_fails {
                return Err("GraphQL: Resource not accessible by integration".into());
            }
            return Ok(
                json!({"data": {"addPullRequestReviewThreadReply": {"comment": {"id": "C1"}}}})
                    .to_string(),
            );
        }
        if call.contains("resolveReviewThread") {
            return Ok(
                json!({"data": {"resolveReviewThread": {"thread": {"isResolved": true}}}})
                    .to_string(),
            );
        }
        Ok("{}".into())
    })
    .0
}

#[test]
fn github_replies_in_the_review_thread_of_a_comment_and_resolves_it_on_its_own() {
    let tools = github_threads(false);
    let link = "https://github.com/o/r/pull/7/files#discussion_r11";
    assert_eq!(
        Hosts::new(&tools).reply_to_review_comment(link, REPLY),
        Ok(())
    );
    let calls = tools.calls.take();
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert!(
        calls
            .iter()
            .all(|call| call.starts_with("gh api --hostname github.com graphql "))
    );
    assert!(
        calls[1].contains("cursor=c1"),
        "the thread is on the second page: {}",
        calls[1]
    );
    assert!(
        calls[2].contains("addPullRequestReviewThreadReply"),
        "{}",
        calls[2]
    );
    assert!(
        calls[2].contains(" -f thread=T2 -f body=Fixed in abc1234: Rename it"),
        "{}",
        calls[2]
    );

    // Resolving is a step of its own, so a retry after a failed resolve does not reply again.
    assert_eq!(Hosts::new(&tools).resolve_review_comment(link), Ok(()));
    let calls = tools.calls.take();
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert!(calls[2].contains("resolveReviewThread"), "{}", calls[2]);
    assert!(calls[2].ends_with(" -f thread=T2"), "{}", calls[2]);
    assert!(
        !calls
            .iter()
            .any(|call| call.contains("addPullRequestReviewThreadReply"))
    );

    let tools = github_threads(true);
    let problem = Hosts::new(&tools)
        .reply_to_review_comment(link, REPLY)
        .unwrap_err();
    assert!(problem.0.contains("Resource not accessible"), "{problem:?}");
}

#[test]
fn github_answers_a_conversation_comment_or_review_body_with_a_linking_comment_and_resolves_nothing()
 {
    for link in [
        "https://github.com/o/r/pull/7#issuecomment-12",
        "https://github.com/o/r/pull/7#pullrequestreview-13",
    ] {
        let tools = Script::printing(json!({"id": 99}).to_string());
        assert_eq!(
            Hosts::new(&tools).reply_to_review_comment(link, REPLY),
            Ok(())
        );
        assert_eq!(Hosts::new(&tools).resolve_review_comment(link), Ok(()));
        assert_eq!(
            *tools.calls.borrow(),
            [format!(
                "gh api --hostname github.com --method POST repos/o/r/issues/7/comments -f body={REPLY} (in reply to {link})"
            )]
        );
    }
}

/// Azure answers the pull request, then the reply (unless `reply_fails`) and the thread's new status.
fn azure_thread(reply_fails: bool) -> (Script, std::rc::Rc<RefCell<Vec<Value>>>) {
    answering(move |call| {
        if call.starts_with("az repos pr show") {
            return Ok(json!({
                "pullRequestId": 535,
                "repository": {"id": "11111111-2222-3333-4444-555555555555", "name": "Repo", "project": {"name": "Proj"}}
            })
            .to_string());
        }
        if call.contains("--resource pullRequestThreadComments ") {
            if reply_fails {
                return Err("ERROR: forbidden".into());
            }
            return Ok(json!({"id": 3}).to_string());
        }
        Ok(json!({"id": 5, "status": "fixed"}).to_string())
    })
}

#[test]
fn azure_replies_to_the_thread_of_a_comment_and_sets_it_fixed_on_its_own() {
    let (tools, bodies) = azure_thread(false);
    let link = format!("{AZURE_PR}?discussionId=5&commentId=2");
    let route = "--route-parameters project=Proj repositoryId=11111111-2222-3333-4444-555555555555 pullRequestId=535 threadId=5";
    assert_eq!(
        Hosts::new(&tools).reply_to_review_comment(&link, REPLY),
        Ok(())
    );
    let calls = tools.calls.take();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(
        calls[1].contains("--resource pullRequestThreadComments"),
        "{}",
        calls[1]
    );
    assert!(
        calls[1].contains(&format!("{route} --http-method POST --in-file ")),
        "{}",
        calls[1]
    );
    assert!(
        !calls.iter().any(|call| call.contains(REPLY)),
        "the reply is never an argument"
    );

    assert_eq!(Hosts::new(&tools).resolve_review_comment(&link), Ok(()));
    let calls = tools.calls.take();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(
        calls[1].contains("--resource pullRequestThreads"),
        "{}",
        calls[1]
    );
    assert!(
        calls[1].contains(&format!("{route} --http-method PATCH --in-file ")),
        "{}",
        calls[1]
    );
    assert_eq!(
        *bodies.borrow(),
        [
            json!({"content": REPLY, "parentCommentId": 2, "commentType": 1}),
            json!({"status": "fixed"})
        ]
    );

    let (tools, _) = azure_thread(true);
    let problem = Hosts::new(&tools)
        .reply_to_review_comment(&link, REPLY)
        .unwrap_err();
    assert!(
        problem.0.contains("could not reply to the review comment"),
        "{problem:?}"
    );
}

#[test]
fn a_comment_link_in_another_spelling_is_answered_on_its_canonical_pull_request() {
    let tools = github_threads(false);
    let link = "https://www.GitHub.com/%6F/R/PULL/7/files#discussion_r11";
    assert_eq!(
        Hosts::new(&tools).reply_to_review_comment(link, REPLY),
        Ok(())
    );
    assert_eq!(Hosts::new(&tools).resolve_review_comment(link), Ok(()));
    let calls = tools.calls.take();
    assert!(
        calls[0].contains(" -f owner=o -f repo=r -F number=7"),
        "{}",
        calls[0]
    );

    let tools = Script::printing(json!({"id": 99}).to_string());
    let link = "https://github.com/O/r/PULL/7#issuecomment-12";
    assert_eq!(
        Hosts::new(&tools).reply_to_review_comment(link, REPLY),
        Ok(())
    );
    assert!(
        tools.calls.borrow()[0]
            .ends_with("(in reply to https://github.com/o/r/pull/7#issuecomment-12)"),
        "{:?}",
        tools.calls.borrow()
    );

    let (tools, _) = azure_thread(false);
    let legacy = "https://org.visualstudio.com/DefaultCollection/Proj/_git/Repo/pullrequest/535?discussionId=5&commentId=2";
    assert_eq!(
        Hosts::new(&tools).reply_to_review_comment(legacy, REPLY),
        Ok(())
    );
    assert_eq!(Hosts::new(&tools).resolve_review_comment(legacy), Ok(()));
    assert!(
        tools.calls.borrow()[0].contains("https://dev.azure.com/org"),
        "{:?}",
        tools.calls.borrow()
    );
}

/// The snapshot a watch reads from the host of `case`, and the calls it made.
fn snapshot(
    case: &Case,
    state: PrState,
    checks: &'static [(&'static str, &'static str)],
    conflicts: bool,
) -> (watch::Snapshot, Vec<String>) {
    let print = case.watch;
    let tools = Script::printing_for(move |call| print(state, checks, conflicts, call));
    let adapter = url_adapter(case.url).unwrap();
    let snapshot = adapter.snapshot(&tools, case.url).unwrap();
    (snapshot, tools.calls.take())
}

/// The checks of `snapshot` as `(name, bucket)`.
fn buckets(snapshot: &watch::Snapshot) -> Vec<(&str, &str)> {
    snapshot
        .checks
        .iter()
        .map(|check| (check.name.as_str(), check.bucket.as_str()))
        .collect()
}

#[test]
fn both_hosts_read_a_watch_snapshot_with_the_pull_request_before_and_after_its_checks() {
    const CHECKS: &[(&str, &str)] = &[
        ("build", "pass"),
        ("deploy", "cancel"),
        ("lint", "fail"),
        ("test", "pending"),
    ];
    for case in [github(), azure()] {
        for state in [PrState::Open, PrState::Draft] {
            let (snapshot, calls) = snapshot(&case, state, CHECKS, false);
            assert_eq!(snapshot.state, state, "{}", case.url);
            assert_eq!(snapshot.head, WATCH_HEAD);
            assert_eq!(buckets(&snapshot), CHECKS, "{}", case.url);
            assert!(snapshot.applies);
            assert_eq!(snapshot.base, Some(case.clean_base), "{}", case.url);
            let views = calls.iter().filter(|c| c.starts_with(case.watch_view));
            assert_eq!(views.count(), 2, "{calls:?}");
            assert!(calls.first().unwrap().starts_with(case.watch_view));
        }
        let (snapshot, _) = snapshot(&case, PrState::Open, CHECKS, true);
        assert_eq!(snapshot.base, Some(BaseState::Conflicts), "{}", case.url);
    }
}

#[test]
fn both_hosts_report_a_pull_request_without_checks_as_one_no_check_applies_to() {
    for case in [github(), azure()] {
        let (snapshot, _) = snapshot(&case, PrState::Open, &[], false);
        assert!(snapshot.checks.is_empty(), "{}", case.url);
        assert!(!snapshot.applies, "{}", case.url);
    }
}

#[test]
fn both_hosts_read_the_checks_of_a_merged_but_not_of_a_closed_pull_request() {
    for case in [github(), azure()] {
        let (merged, _) = snapshot(&case, PrState::Merged, &[("build", "pass")], false);
        assert_eq!(merged.state, PrState::Merged, "{}", case.url);
        assert_eq!(merged.head, WATCH_HEAD);
        assert_eq!(buckets(&merged), [("build", "pass")], "{}", case.url);
        assert!(merged.applies);

        let (closed, calls) = snapshot(&case, PrState::Closed, &[("build", "pass")], false);
        assert_eq!(closed.state, PrState::Closed, "{}", case.url);
        assert_eq!(closed.head, WATCH_HEAD);
        assert!(closed.checks.is_empty());
        assert_eq!(calls.len(), 1, "{calls:?}");
    }
}

#[test]
fn azure_reads_the_checks_of_a_completed_pull_request_without_its_deleted_source_branch() {
    let mut azure = AzureWatch::new(&[("build", "pass")]);
    azure.status = azure_state(PrState::Merged);
    azure.refs = json!([]);
    let tools = Script::printing_for(move |call| azure.print(call));
    let snapshot = azure::Azure.snapshot(&tools, AZURE_PR).unwrap();
    assert_eq!(snapshot.state, PrState::Merged);
    assert_eq!(buckets(&snapshot), [("build", "pass")]);
    let calls = tools.calls.take();
    assert!(
        !calls
            .iter()
            .any(|call| call.starts_with("az repos ref list")),
        "{calls:?}"
    );
}

#[test]
fn a_failure_reading_the_checks_of_a_merged_pull_request_still_gives_not_open() {
    // GitHub: `gh pr checks` fails after the pull request was read.
    let tools = Script::printing_for(|call| {
        if call.starts_with("gh pr checks") {
            "not json".into()
        } else {
            (github().watch)(PrState::Merged, &[], false, call)
        }
    });
    let snapshot = url_adapter(github().url)
        .unwrap()
        .snapshot(&tools, github().url)
        .unwrap();
    assert_eq!(snapshot.state, PrState::Merged);
    assert!(snapshot.checks.is_empty());

    // Azure DevOps: the iterations of the completed pull request cannot be read.
    let tools = Script::printing_for(|call| {
        if call.contains(" pullRequestIterations ") {
            "not json".into()
        } else {
            let mut azure = AzureWatch::new(&[("build", "pass")]);
            azure.status = azure_state(PrState::Merged);
            azure.print(call)
        }
    });
    let snapshot = azure::Azure.snapshot(&tools, AZURE_PR).unwrap();
    assert_eq!(snapshot.state, PrState::Merged);
    assert!(snapshot.checks.is_empty());
    assert!(!snapshot.applies);
}

#[test]
fn azure_cannot_confirm_a_merge_status_after_completion_so_it_stays_pending() {
    let mut azure = azure_status_watch("succeeded", &[]);
    azure.status = azure_state(PrState::Merged);
    azure.statuses["value"][0]["targetUrl"] =
        json!(format!("{AZURE_BUILD_LINK}&view=results%20summary"));
    azure.builds["value"][0]["sourceBranch"] = json!("refs/pull/535/merge");
    azure.builds["value"][0]["sourceVersion"] = json!("merge123");
    let tools = Script::printing_for(move |call| azure.print(call));
    let snapshot = azure::Azure.snapshot(&tools, AZURE_PR).unwrap();
    assert_eq!(buckets(&snapshot), [("Pipeline: External scan", "pending")]);
}

const WATCH_HEAD: &str = "abc12340abc12340abc12340abc12340abc12340";
const MOVED_HEAD: &str = "fed43210fed43210fed43210fed43210fed43210";
const AZURE_TARGET_REPOSITORY: &str = "8dc7998f-6255-4639-b63a-999abbd0c027";
const AZURE_TARGET_PROJECT: &str = "0def4ab2-04ae-4e43-b3d4-cb712affb845";
const AZURE_FORK_REPOSITORY: &str = "9cd20387-6bd4-4c09-85e4-c41e21701f5d";
const AZURE_FORK_PROJECT: &str = "273c9362-71df-4440-9a6b-6e903c3c3151";
const AZURE_PR: &str = "https://dev.azure.com/org/Proj/_git/Repo/pullrequest/535";
const AZURE_BUILD_LINK: &str = "https://dev.azure.com/org/Proj/_build/results?buildId=42";
const AZURE_BUILD_CALL: &str = "az devops invoke --organization https://dev.azure.com/org --area build --resource builds --route-parameters project=Proj --query-parameters buildIds=42 --api-version 7.1 --output json --detect false";

/// The checks of the Azure pull request `azure` prints, as `(name, bucket)`.
fn azure_checks(azure: AzureWatch) -> Vec<(String, String)> {
    let tools = Script::printing_for(move |call| azure.print(call));
    let snapshot = azure::Azure.snapshot(&tools, AZURE_PR).unwrap();
    buckets(&snapshot)
        .into_iter()
        .map(|(name, bucket)| (name.to_string(), bucket.to_string()))
        .collect()
}

fn azure_policy(name: &str, started: &str) -> Value {
    json!({"status": "approved", "startedDate": started, "configuration": {"isEnabled": true, "isBlocking": true, "type": {"displayName": name}}})
}

#[test]
fn azure_counts_a_build_only_for_the_current_iteration() {
    let check = |name: &str, bucket: &str| vec![(name.to_string(), bucket.to_string())];
    let mut current = AzureWatch::new(&[]);
    current.policies = json!([azure_policy("Build", "2026-01-01T00:00:01Z")]);
    assert_eq!(azure_checks(current), check("Build", "pass"));

    // Azure has not caught up with the head yet.
    let mut stale_iteration = AzureWatch::new(&[]);
    stale_iteration.policies = json!([azure_policy("Build", "2026-01-01T00:00:01Z")]);
    stale_iteration.iterations =
        json!({"value": [{"id": 1, "sourceRefCommit": {"commitId": "old"}}]});
    assert_eq!(
        azure_checks(stale_iteration),
        check("Azure is updating the current PR iteration", "pending")
    );

    // A build that started before the current iteration says nothing about it, approved or not.
    let mut stale_build = AzureWatch::new(&[]);
    stale_build.policies = json!([azure_policy("Build", "2025-12-31T00:00:00Z")]);
    assert_eq!(azure_checks(stale_build), check("Build", "pending"));

    let mut reviewers = azure_policy("Minimum number of reviewers", "2025-12-31T00:00:00Z");
    reviewers["context"] = json!({"buildId": 42});
    let mut stale_reviewers = AzureWatch::new(&[]);
    stale_reviewers.policies = json!([reviewers]);
    assert_eq!(
        azure_checks(stale_reviewers),
        check("Minimum number of reviewers", "pending")
    );
}

/// A PR-wide status whose target names a pipeline build of the live source branch.
fn azure_status_watch(state: &str, iteration_statuses: &[(&str, &str)]) -> AzureWatch {
    let mut azure = AzureWatch::new(iteration_statuses);
    azure.statuses = json!({"value": [{
        "id": 9,
        "state": state,
        "context": {"genre": "Pipeline", "name": "External scan"},
        "targetUrl": AZURE_BUILD_LINK
    }]});
    azure.builds = json!({"value": [{
        "id": 42,
        "repository": {"id": AZURE_TARGET_REPOSITORY},
        "sourceBranch": "refs/heads/feature/x",
        "sourceVersion": WATCH_HEAD,
        "status": "inProgress",
        "result": "failed"
    }]});
    azure
}

/// Evaluates the wait's first poll with an expired timeout and no real sleeping.
fn watch_azure_once(tools: &Script) -> crate::pr::wait::Waited {
    try_watch_azure_once(tools).unwrap()
}

fn try_watch_azure_once(tools: &Script) -> Result<crate::pr::wait::Waited, ToolProblem> {
    Hosts::new(tools).watch(
        AZURE_PR,
        &Options {
            timeout: Duration::ZERO,
            ..Options::default()
        },
        &ImmediateClock,
        &mut |_| {},
        &mut |_| {},
    )
}

#[test]
fn azure_fork_wait_reads_the_live_fork_and_collects_checks_from_the_target() {
    let show = azure().state_call;
    for (project, name, branch) in [
        (AZURE_FORK_PROJECT, "ForkProj", "feature/with\u{a0}space"),
        (AZURE_TARGET_PROJECT, "Proj", "feature/x"),
    ] {
        let mut azure = azure_status_watch("succeeded", &[("Iteration scan", "pass")]).with_fork();
        let reference = format!("refs/heads/{branch}");
        azure.fork_source["repository"]["project"] = json!({"id": project, "name": name});
        if project == AZURE_FORK_PROJECT {
            azure.source_ref = "refs/pull/535/source";
        }
        azure.fork_source["name"] = json!(reference);
        azure.policies = json!([azure_policy("Build validation", "2026-01-01T00:00:01Z")]);
        azure.builds["value"][0]["repository"]["id"] = json!(AZURE_FORK_REPOSITORY);
        azure.builds["value"][0]["sourceBranch"] = json!(reference);
        azure.refs = json!([
            {"name": format!("{reference}-stale"), "objectId": MOVED_HEAD},
            {"name": reference, "objectId": WATCH_HEAD}
        ]);
        let refs = format!(
            "az repos ref list --organization https://dev.azure.com/org --project {project} --repository {AZURE_FORK_REPOSITORY} --filter=heads/{branch} --output json --detect false"
        );
        let fork_refs = refs.clone();
        let tools = Script::printing_for(move |call| {
            // The target has a same-named branch at a different commit.
            if call.starts_with("az repos ref list") && call != fork_refs {
                return json!([{"name": reference, "objectId": MOVED_HEAD}]).to_string();
            }
            azure.print(call)
        });
        let waited = watch_azure_once(&tools);
        assert_eq!(waited.outcome, Outcome::Passed, "{name}");
        assert_eq!(waited.head, WATCH_HEAD, "{name}");
        assert_eq!(
            waited.checks.len(),
            3,
            "policy, iteration and PR-wide status"
        );

        let target = |resource, iteration: &str| {
            format!(
                "az devops invoke --organization https://dev.azure.com/org --area git --resource {resource} --route-parameters project=Proj repositoryId={AZURE_TARGET_REPOSITORY} pullRequestId=535{iteration} --api-version 7.1 --output json --detect false"
            )
        };
        let poll = [
            show.into(),
            refs.clone(),
            target("pullRequestIterations", ""),
            "az repos pr policy list --id 535 --organization https://dev.azure.com/org --top 100 --skip 0 --output json --detect false".into(),
            target("pullRequestStatuses", ""),
            target("pullRequestIterationStatuses", " iterationId=1"),
            AZURE_BUILD_CALL.into(),
            show.into(),
            refs,
        ];
        assert_eq!(
            *tools.calls.borrow(),
            [poll.clone(), poll].concat(),
            "{name}"
        );
    }
}

#[test]
fn azure_fork_wait_counts_builds_only_for_the_repository_that_owns_the_ref() {
    let uppercase_fork = AZURE_FORK_REPOSITORY.to_ascii_uppercase();
    let uppercase_target = AZURE_TARGET_REPOSITORY.to_ascii_uppercase();
    for (reference, version, repository, outcome) in [
        (
            "refs/heads/feature/x",
            WATCH_HEAD,
            AZURE_TARGET_REPOSITORY,
            Outcome::Timeout,
        ),
        (
            "refs/pull/535/merge",
            "merge123",
            AZURE_FORK_REPOSITORY,
            Outcome::Timeout,
        ),
        (
            "refs/heads/feature/x",
            WATCH_HEAD,
            uppercase_fork.as_str(),
            Outcome::Passed,
        ),
        (
            "refs/heads/feature/X",
            WATCH_HEAD,
            uppercase_fork.as_str(),
            Outcome::Timeout,
        ),
        (
            "refs/pull/535/merge",
            "merge123",
            uppercase_target.as_str(),
            Outcome::Passed,
        ),
    ] {
        let mut azure = azure_status_watch("succeeded", &[]).with_fork();
        azure.builds["value"][0]["sourceBranch"] = json!(reference);
        azure.builds["value"][0]["sourceVersion"] = json!(version);
        azure.builds["value"][0]["repository"]["id"] = json!(repository);
        let tools = Script::printing_for(move |call| azure.print(call));
        assert_eq!(
            watch_azure_once(&tools).outcome,
            outcome,
            "{repository} {reference}"
        );
    }
}

#[test]
fn azure_fork_wait_stays_pending_until_both_azure_commits_match_the_live_head() {
    for stale_iteration in [true, false] {
        let mut azure = AzureWatch::new(&[("Iteration scan", "fail")]).with_fork();
        if stale_iteration {
            azure.iterations["value"][0]["sourceRefCommit"]["commitId"] = json!(MOVED_HEAD);
        } else {
            azure.calculated_source = MOVED_HEAD;
        }
        let tools = Script::printing_for(move |call| azure.print(call));
        let waited = watch_azure_once(&tools);
        assert_eq!(waited.outcome, Outcome::Timeout);
        assert_eq!(waited.head, WATCH_HEAD);
        assert_eq!(
            waited.checks[0].name,
            "Azure is updating the current PR iteration"
        );
        assert!(
            !tools
                .calls
                .borrow()
                .iter()
                .any(|call| call.contains("Statuses ") || call.contains("policy list")),
            "checks must not be collected against a stale head: {:?}",
            tools.calls.borrow()
        );
    }
}

#[test]
fn azure_fork_snapshot_retains_checks_only_when_the_source_and_target_are_the_same() {
    for (path, value, same_identity) in [
        (
            "/forkSource/repository/id",
            json!("446fcf85-27e5-4272-a6d2-33f8f6cce3a4"),
            false,
        ),
        (
            "/forkSource/repository/id",
            json!(AZURE_FORK_REPOSITORY.to_ascii_uppercase()),
            true,
        ),
        (
            "/forkSource/repository/project/id",
            json!(AZURE_TARGET_PROJECT),
            false,
        ),
        (
            "/forkSource/repository/project/id",
            json!(AZURE_FORK_PROJECT.to_ascii_uppercase()),
            true,
        ),
        ("/forkSource/name", json!("refs/heads/feature/X"), false),
        (
            "/repository/id",
            json!("98e925df-9f6d-4675-a84a-1580cd68a5f6"),
            false,
        ),
        (
            "/repository/id",
            json!(AZURE_TARGET_REPOSITORY.to_ascii_uppercase()),
            true,
        ),
    ] {
        let mut azure = AzureWatch::new(&[("Iteration scan", "fail")]).with_fork();
        azure.source_ref = "refs/pull/535/source";
        let collected = Cell::new(false);
        let tools = Script::printing_for(move |call| {
            if call.contains("--filter=heads/feature/X") {
                return json!([{"name": "refs/heads/feature/X", "objectId": WATCH_HEAD}])
                    .to_string();
            }
            let mut response = azure.print(call);
            if call.contains(" pullRequestIterationStatuses ") {
                collected.set(true);
            }
            if call.starts_with("az repos pr show") && collected.get() {
                let mut data: Value = serde_json::from_str(&response).unwrap();
                *data.pointer_mut(path).unwrap() = value.clone();
                response = data.to_string();
            }
            response
        });
        let snapshot = azure::Azure.snapshot(&tools, AZURE_PR).unwrap();
        assert_eq!(snapshot.head, WATCH_HEAD, "{path}");
        let expected = if same_identity {
            ("Iteration scan", "fail")
        } else {
            ("Azure is updating the current PR iteration", "pending")
        };
        assert_eq!(
            buckets(&snapshot),
            [expected],
            "{path}, same identity: {same_identity}"
        );
    }
}

#[test]
fn azure_fork_wait_reports_a_tool_problem_for_invalid_source_metadata() {
    let show = azure().state_call;
    for (path, value, message) in [
        (
            "/forkSource/name",
            json!("refs/heads/different"),
            "inconsistent fork source metadata",
        ),
        (
            "/forkSource/name",
            json!("refs/heads/../feature/x"),
            "invalid source branch",
        ),
        (
            "/forkSource/name",
            json!("refs/heads/feature.lock/x"),
            "invalid source branch",
        ),
        (
            "/forkSource/name",
            json!("refs/heads/feature/with space"),
            "invalid source branch",
        ),
        (
            "/forkSource/repository/id",
            json!(AZURE_TARGET_REPOSITORY),
            "inconsistent fork source metadata",
        ),
        (
            "/forkSource/repository/id",
            json!("ForkRepo"),
            "fork repository ID",
        ),
        (
            "/forkSource/repository/project/id",
            Value::Null,
            "fork project ID",
        ),
        ("/repository/id", json!("Repo"), "target repository ID"),
        (
            "/sourceRefName",
            json!("refs/pull/536/source"),
            "inconsistent fork source metadata",
        ),
    ] {
        let mut azure = AzureWatch::new(&[("Iteration scan", "pass")]).with_fork();
        if message == "invalid source branch" {
            azure.source_ref = "refs/pull/535/source";
        }
        let tools = Script::printing_for(move |call| {
            let mut data: Value = serde_json::from_str(&azure.print(call)).unwrap();
            *data.pointer_mut(path).unwrap() = value.clone();
            data.to_string()
        });
        let problem = try_watch_azure_once(&tools).unwrap_err();
        assert!(problem.0.contains(message), "{path}: {}", problem.0);
        assert_eq!(*tools.calls.borrow(), [show], "{path}");
    }
}

#[test]
fn azure_fork_wait_reports_a_tool_problem_when_the_exact_live_ref_cannot_be_proven() {
    let exact = json!({"name": "refs/heads/feature/x", "objectId": WATCH_HEAD});
    for (refs, message) in [
        (
            json!([{"name": "refs/heads/feature/x-more", "objectId": WATCH_HEAD}]),
            "source branch was not found",
        ),
        (json!([exact, exact]), "more than one exact match"),
        (
            json!([{"name": "refs/heads/feature/x", "objectId": "stale"}]),
            "no valid source head",
        ),
        (
            json!([{"name": "refs/heads/feature/x", "objectId": "0000000000000000000000000000000000000000"}]),
            "no valid source head",
        ),
    ] {
        let mut azure = AzureWatch::new(&[]).with_fork();
        azure.refs = refs;
        let tools = Script::printing_for(move |call| azure.print(call));
        let problem = try_watch_azure_once(&tools).unwrap_err();
        assert!(problem.0.contains(message), "{}", problem.0);
        assert_eq!(
            tools.calls.borrow().len(),
            2,
            "read only the PR and source branch"
        );
    }

    let azure = AzureWatch::new(&[]).with_fork();
    let tools = Script {
        answer: Box::new(move |call, _| {
            Ok(if call.starts_with("az repos ref list") {
                ToolOutput {
                    code: Some(1),
                    stdout: String::new(),
                    stderr: "403 Forbidden".into(),
                }
            } else {
                success(azure.print(call))
            })
        }),
        calls: RefCell::new(Vec::new()),
    };
    let problem = try_watch_azure_once(&tools).unwrap_err();
    assert!(
        problem.0.contains("read the source branch"),
        "{}",
        problem.0
    );
    assert!(problem.0.contains("check your repository"), "{}", problem.0);
    assert_eq!(
        tools.calls.borrow().len(),
        2,
        "read only the PR and source branch"
    );
}

#[test]
fn azure_fork_wait_needs_no_live_source_for_a_closed_or_merged_pull_request() {
    // A completed pull request reads its checks best effort; this fork's source is not usable, so none.
    for state in [PrState::Merged, PrState::Closed] {
        let mut response = AzureWatch::new(&[]).with_fork();
        response.status = azure_state(state);
        response.fork_source["repository"] = Value::Null;
        let tools = Script::printing_for(move |call| response.print(call));
        let waited = watch_azure_once(&tools);
        assert_eq!(waited.outcome, Outcome::NotOpen);
        assert_eq!(waited.state, state);
        assert_eq!(*tools.calls.borrow(), [azure().state_call]);
    }
}

#[test]
fn azure_wait_uses_the_proven_status_outcome_and_only_requests_build_metadata() {
    // Git permits a nonbreaking space in a ref, and same-repository Azure watch must preserve it.
    const REFERENCE: &str = "refs/heads/feature/with\u{a0}space";
    for (state, repository, bucket, outcome) in [
        ("succeeded", "Repo-123", "pass", Outcome::Passed),
        ("succeeded", "repo-123", "pending", Outcome::Timeout),
        ("failed", "Repo-123", "fail", Outcome::Failed),
        ("canceled", "Repo-123", "cancel", Outcome::Cancelled),
        ("notApplicable", "Repo-123", "skipping", Outcome::Passed),
    ] {
        let mut azure = azure_status_watch(state, &[("Build validation", "pass")]);
        azure.target_repository = "Repo-123";
        azure.source_ref = REFERENCE;
        azure.refs[0]["name"] = json!(REFERENCE);
        azure.builds["value"][0]["sourceBranch"] = json!(REFERENCE);
        azure.builds["value"][0]["repository"]["id"] = json!(repository);
        if state == "failed" {
            azure.builds["value"][0]["status"] = json!("completed");
            azure.builds["value"][0]["result"] = json!("succeeded");
        }
        let tools = Script::printing_for(move |call| azure.print(call));
        let waited = watch_azure_once(&tools);
        assert_eq!(waited.outcome, outcome, "{state} for {repository}");
        assert!(
            waited.checks.iter().any(|check| {
                check.name == "Pipeline: External scan"
                    && check.bucket == bucket
                    && check.link == AZURE_PR
            }),
            "{state} should report {bucket} and link to the PR: {:?}",
            waited.checks
        );
        if outcome == Outcome::Failed {
            assert_eq!(waited.failures.len(), 1);
            assert_eq!(waited.failures[0].link, AZURE_PR);
            assert_eq!(waited.failures[0].excerpt, None);
        }
        assert_eq!(
            tools
                .calls
                .borrow()
                .iter()
                .filter(|call| call.contains("--area build "))
                .map(String::as_str)
                .collect::<Vec<_>>(),
            [AZURE_BUILD_CALL; 2],
            "{state}"
        );
    }

    let azure = azure_status_watch("notApplicable", &[]);
    let tools = Script::printing_for(move |call| azure.print(call));
    assert_eq!(watch_azure_once(&tools).outcome, Outcome::NoCi);
}

#[test]
fn azure_reads_distinct_build_ids_in_one_request_per_snapshot() {
    let mut azure = azure_status_watch("succeeded", &[]);
    let mut statuses = vec![azure.statuses["value"][0].clone()];
    for (id, name, build_id) in [(10, "Reuse build", 42), (11, "Merge scan", 43)] {
        statuses.push(json!({
            "id": id,
            "state": "succeeded",
            "context": {"genre": "Pipeline", "name": name},
            "targetUrl": format!("https://dev.azure.com/org/Proj/_build/results?buildId={build_id}")
        }));
    }
    azure.statuses["value"] = json!(statuses);
    let branch = azure.builds["value"][0].clone();
    azure.builds["value"] = json!([
        {
            "id": 43,
            "repository": {"id": AZURE_TARGET_REPOSITORY},
            "sourceBranch": "refs/pull/535/merge",
            "sourceVersion": "merge123"
        },
        branch
    ]);

    let tools = Script::printing_for(move |call| azure.print(call));
    let snapshot = azure::Azure.snapshot(&tools, AZURE_PR).unwrap();
    assert_eq!(
        buckets(&snapshot),
        [
            ("Pipeline: External scan", "pass"),
            ("Pipeline: Merge scan", "pass"),
            ("Pipeline: Reuse build", "pass")
        ]
    );
    assert_eq!(
        tools
            .calls
            .borrow()
            .iter()
            .filter(|call| call.contains("--area build "))
            .cloned()
            .collect::<Vec<_>>(),
        [AZURE_BUILD_CALL.replace("buildIds=42 ", "buildIds=42,43 ")]
    );
}

#[test]
fn azure_wait_accepts_a_build_of_the_current_synthetic_merge_commit() {
    let mut azure = azure_status_watch("succeeded", &[]);
    azure.statuses["value"][0]["targetUrl"] =
        json!(format!("{AZURE_BUILD_LINK}&view=results%20summary"));
    azure.builds["value"][0]["sourceBranch"] = json!("refs/pull/535/merge");
    azure.builds["value"][0]["sourceVersion"] = json!("merge123");
    let tools = Script::printing_for(move |call| azure.print(call));
    assert_eq!(watch_azure_once(&tools).outcome, Outcome::Passed);
}

#[test]
fn azure_keeps_the_latest_status_pending_without_an_unambiguous_build_link() {
    for link in [
        "",
        "https://example.com/org/Proj/_build/results?buildId=42",
        "https://dev.azure.com/other/Proj/_build/results?buildId=42",
        "https://dev.azure.com/org/Other/_build/results?buildId=42",
        "https://someone@dev.azure.com/org/Proj/_build/results?buildId=42",
        "https://dev.azure.com/org/Proj/_build/results?buildId=+42",
        "https://dev.azure.com/org/Proj/_build/results?buildId=0",
        "https://dev.azure.com/org/Proj/_build/results?buildId=42&buildId=43",
        "https://dev.azure.com/org/Proj/_build/results?buildId=42&bu%69ldId=43",
        "https://dev.azure.com/org/Proj/_build/results?buildId=42&view=%",
        "https://dev.azure.com/org/Proj/_build/results?buildId=42&view=%2",
        "https://dev.azure.com/org/Proj/_build/results?buildId=42&view=%2g",
        "https://dev.azure.com/org/Proj/_build/results?buildId=42&vi%ew=results",
    ] {
        let mut azure = azure_status_watch("succeeded", &[]);
        let mut newest = azure.statuses["value"][0].clone();
        newest["id"] = json!(10);
        newest["state"] = json!("notApplicable");
        newest["targetUrl"] = json!(link);
        azure.statuses["value"].as_array_mut().unwrap().push(newest);
        let tools = Script::printing_for(move |call| azure.print(call));
        let snapshot = azure::Azure.snapshot(&tools, AZURE_PR).unwrap();
        assert_eq!(
            buckets(&snapshot),
            [("Pipeline: External scan", "pending")],
            "{link:?}"
        );
        assert!(
            snapshot.applies,
            "{link:?} must leave an applicable pending check"
        );
        assert!(
            tools
                .calls
                .borrow()
                .iter()
                .all(|call| !call.contains("--area build ")),
            "{link:?} must not select a build"
        );
    }
}

#[test]
fn azure_keeps_nonterminal_and_malformed_iteration_statuses_pending_without_build_lookups() {
    for (field, value) in [
        ("state", json!("pending")),
        ("state", json!("futureState")),
        ("state", Value::Null),
        ("iterationId", Value::Null),
        ("iterationId", json!(0)),
        ("iterationId", json!("1")),
    ] {
        let mut azure = azure_status_watch("failed", &[]);
        azure.statuses["value"][0][field] = value;
        let tools = Script::printing_for(move |call| azure.print(call));
        let waited = watch_azure_once(&tools);
        assert_eq!(waited.outcome, Outcome::Timeout, "{field}");
        assert!(
            tools
                .calls
                .borrow()
                .iter()
                .all(|call| !call.contains("--area build ")),
            "{field} must not select a build: {:?}",
            tools.calls.borrow()
        );
    }
}

#[test]
fn azure_wait_times_out_if_build_metadata_cannot_prove_the_current_source() {
    for (field, value) in [
        ("id", json!(43)),
        ("repository", json!({"id": "other-repo"})),
        ("sourceBranch", json!("refs/heads/other")),
        ("sourceVersion", json!("old")),
        ("sourceVersion", Value::Null),
    ] {
        let mut azure = azure_status_watch("succeeded", &[]);
        azure.builds["value"][0][field] = value;
        let tools = Script::printing_for(move |call| azure.print(call));
        assert_eq!(
            watch_azure_once(&tools).outcome,
            Outcome::Timeout,
            "{field}"
        );
        assert!(
            tools
                .calls
                .borrow()
                .iter()
                .any(|call| call == AZURE_BUILD_CALL),
            "a status with malformed {field} metadata should have requested the build: {:?}",
            tools.calls.borrow()
        );
    }

    let azure = azure_status_watch("succeeded", &[]);
    let tools = Script {
        answer: Box::new(move |call, _| {
            Ok(if call == AZURE_BUILD_CALL {
                ToolOutput {
                    code: Some(1),
                    stdout: String::new(),
                    stderr: "Access denied".into(),
                }
            } else {
                success(azure.print(call))
            })
        }),
        calls: RefCell::new(Vec::new()),
    };
    assert_eq!(watch_azure_once(&tools).outcome, Outcome::Timeout);
}

#[test]
fn azure_wait_leaves_ambiguous_or_incomplete_build_lists_pending() {
    let azure = azure_status_watch("succeeded", &[]);
    let build = &azure.builds["value"][0];
    let mut stale = build.clone();
    stale["sourceVersion"] = json!("old");

    for (case, response) in [
        ("missing", json!({"value": []})),
        ("duplicate", json!({"value": [build, build]})),
        ("conflicting", json!({"value": [build, stale]})),
        ("malformed record", json!({"value": [build, {}]})),
        ("malformed list", json!({"value": build})),
        (
            "partial list",
            json!({"value": [build], "continuation_token": "next"}),
        ),
    ] {
        let mut azure = azure_status_watch("succeeded", &[]);
        azure.builds = response;
        let tools = Script::printing_for(move |call| azure.print(call));
        assert_eq!(watch_azure_once(&tools).outcome, Outcome::Timeout, "{case}");
    }
}

#[test]
fn azure_drops_checks_when_the_live_source_head_moves_during_a_build_lookup() {
    let branch = azure_status_watch("failed", &[]);
    let mut fork = azure_status_watch("failed", &[]).with_fork();
    fork.builds["value"][0]["repository"]["id"] = json!(AZURE_FORK_REPOSITORY);
    for azure in [branch, fork] {
        let build_read = Cell::new(false);
        let tools = Script::printing_for(move |call| {
            if call == AZURE_BUILD_CALL {
                build_read.set(true);
            }
            if call.starts_with("az repos ref list") && build_read.get() {
                return json!([{"name": "refs/heads/feature/x", "objectId": MOVED_HEAD}])
                    .to_string();
            }
            azure.print(call)
        });
        let snapshot = azure::Azure.snapshot(&tools, AZURE_PR).unwrap();
        assert_eq!(snapshot.head, MOVED_HEAD);
        assert_eq!(
            buckets(&snapshot),
            [("Azure is updating the current PR iteration", "pending")]
        );
        assert!(
            tools
                .calls
                .borrow()
                .iter()
                .any(|call| call == AZURE_BUILD_CALL),
            "the source head must move after the build read: {:?}",
            tools.calls.borrow()
        );
    }
}

#[test]
fn azure_fork_wait_reports_head_changed_after_a_push_during_the_poll() {
    let azure = AzureWatch::new(&[("Iteration scan", "fail")]).with_fork();
    let status_reads = Cell::new(0);
    let tools = Script::printing_for(move |call| {
        if call.contains(" pullRequestIterationStatuses ") {
            status_reads.set(status_reads.get() + 1);
        }
        if call.starts_with("az repos ref list") && status_reads.get() >= 2 {
            return json!([{"name": "refs/heads/feature/x", "objectId": MOVED_HEAD}]).to_string();
        }
        azure.print(call)
    });
    let waited = watch_azure_once(&tools);
    assert_eq!(waited.outcome, Outcome::HeadChanged);
    assert_eq!(waited.head, WATCH_HEAD);
    assert_eq!(waited.new_head.as_deref(), Some(MOVED_HEAD));
    assert!(
        waited.checks.is_empty(),
        "discard work for the old head: {:?}",
        waited.checks
    );
}

#[test]
fn azure_wait_leaves_synthetic_merge_evidence_pending_when_the_merge_changes_during_the_poll() {
    for (field, value) in [
        ("mergeStatus", json!("queued")),
        ("lastMergeCommit", json!({"commitId": "new-merge"})),
        ("lastMergeSourceCommit", json!({"commitId": "old-source"})),
    ] {
        let mut azure = azure_status_watch("failed", &[("Build validation", "pass")]);
        if field == "lastMergeCommit" {
            azure = azure.with_fork();
        }
        azure.builds["value"][0]["sourceBranch"] = json!("refs/pull/535/merge");
        azure.builds["value"][0]["sourceVersion"] = json!("merge123");
        let pr_views = Cell::new(0);
        let tools = Script::printing_for(move |call| {
            let output = azure.print(call);
            if !call.starts_with("az repos pr show") {
                return output;
            }
            let prior = pr_views.replace(pr_views.get() + 1);
            if prior % 2 == 0 {
                return output;
            }
            let mut updated: Value = serde_json::from_str(&output).unwrap();
            updated[field] = value.clone();
            updated.to_string()
        });
        let waited = watch_azure_once(&tools);
        assert_eq!(waited.outcome, Outcome::Timeout, "{field}");
        assert!(
            waited.checks.iter().any(|check| check.bucket == "pending"),
            "a change to {field} should leave the status pending: {:?}",
            waited.checks
        );
        assert!(
            tools
                .calls
                .borrow()
                .iter()
                .any(|call| call == AZURE_BUILD_CALL),
            "the change to {field} must follow the build read: {:?}",
            tools.calls.borrow()
        );
    }
}

#[test]
fn azure_watch_reports_a_bounded_failed_task_log_and_keeps_checks_without_logs() {
    let tools = failed_azure_watch_tools();
    let waited = Hosts::new(&tools)
        .watch(
            AZURE_PR,
            &Options::default(),
            &ImmediateClock,
            &mut |_| {},
            &mut |_| {},
        )
        .unwrap();

    assert_eq!(waited.exit_code, 2);
    let failures = &waited.failures;
    assert_eq!(
        failures
            .iter()
            .map(|failure| failure.name.as_str())
            .collect::<Vec<_>>(),
        [
            "Compile",
            "Compile again",
            "Integration",
            "Package",
            "Publish",
            "External scan"
        ]
    );
    assert_eq!(
        failures[0].link,
        "https://dev.azure.com/org/Proj/_build/results?buildId=42"
    );
    assert_eq!(
        failures[2].link,
        "https://dev.azure.com/org/Proj/_build/results?buildId=43"
    );
    assert_eq!(failures[5].link, AZURE_PR);
    let excerpt = failures[0]
        .excerpt
        .as_deref()
        .expect("the Compile failure must have a task log");
    assert!(
        excerpt.len() <= 4096,
        "a long log line exceeded the byte cap: {} bytes",
        excerpt.len()
    );
    assert!(
        excerpt.ends_with("compiler exited with code 1"),
        "log lost the failure: {excerpt:?}"
    );
    assert!(
        excerpt.starts_with('🦀'),
        "excerpt cut through the first UTF-8 character"
    );
    let line_limited = failures[3]
        .excerpt
        .as_deref()
        .expect("the Package failure must have a task log");
    assert_eq!(
        line_limited.lines().count(),
        40,
        "excerpt exceeded the line cap"
    );
    assert!(
        line_limited.starts_with("output 1\n"),
        "excerpt retained an older line: {line_limited:?}"
    );
    assert!(
        line_limited.ends_with("output 40"),
        "excerpt omitted the final line: {line_limited:?}"
    );
    for index in [1, 2, 4, 5] {
        assert_eq!(
            failures[index].excerpt, None,
            "{} must be reported without a log",
            failures[index].name
        );
    }
    assert!(
        crate::pr::wait::render(&waited).contains("compiler exited with code 1"),
        "text output did not show the failed task log"
    );
    let calls = tools.calls.borrow();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.contains("--resource timeline "))
            .count(),
        3,
        "the wait attempted unexpected build log lookups: {calls:?}"
    );
}

/// A failed GitHub watch whose base branch has `build` failing, `lint` passing and nothing for `other`;
/// `base_ok` false makes every base lookup fail.
fn github_failures(base_ok: bool) -> (Script, crate::pr::wait::Waited) {
    let case = github();
    let tools = Script {
        answer: Box::new(move |call, _| {
            let output = |stdout: Value| ToolOutput {
                code: Some(if base_ok { 0 } else { 1 }),
                stdout: stdout.to_string(),
                stderr: "boom".into(),
            };
            Ok(if call.starts_with("gh api") {
                if call.contains("/check-runs?") {
                    output(json!({"check_runs": [
                        {"name": "build", "conclusion": "failure"},
                        {"name": "lint", "conclusion": "success"}
                    ]}))
                } else {
                    output(json!({"statuses": [{"context": "deploy", "state": "success"}]}))
                }
            } else if call.ends_with("--json baseRefName") {
                output(json!({"baseRefName": "release/1.0"}))
            } else if call.starts_with("gh run view") {
                success(String::new())
            } else {
                success((case.watch)(
                    PrState::Open,
                    &[
                        ("build", "fail"),
                        ("lint", "fail"),
                        ("deploy", "fail"),
                        ("other", "fail"),
                    ],
                    false,
                    call,
                ))
            })
        }),
        calls: RefCell::new(Vec::new()),
    };
    let waited = Hosts::new(&tools)
        .watch(
            case.url,
            &Options::default(),
            &ImmediateClock,
            &mut |_| {},
            &mut |_| {},
        )
        .unwrap();
    (tools, waited)
}

#[test]
fn github_wait_says_whether_failed_checks_also_fail_on_the_base() {
    let (tools, waited) = github_failures(true);
    assert_eq!(waited.outcome, Outcome::Failed);
    assert_eq!(
        waited
            .failures
            .iter()
            .map(|failure| failure.base_result)
            .collect::<Vec<_>>(),
        [
            BaseResult::Failing,
            BaseResult::Passing,
            BaseResult::Passing,
            BaseResult::Unknown
        ]
    );
    let text = crate::pr::wait::render(&waited);
    assert!(
        text.contains("build also fails on the base branch."),
        "{text}"
    );
    assert!(text.contains("lint passes on the base branch."), "{text}");
    assert!(text.contains("other: base result unknown."), "{text}");
    let calls = tools.calls.borrow();
    assert!(
        calls.contains(&"gh api repos/o/r/commits/release/1.0/check-runs?per_page=100".to_string()),
        "{calls:?}"
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.starts_with("gh api"))
            .count(),
        2
    );
}

#[test]
fn a_failed_base_lookup_leaves_the_outcome_and_gives_unknown() {
    let (_, waited) = github_failures(false);
    assert_eq!((waited.outcome, waited.exit_code), (Outcome::Failed, 2));
    assert!(
        waited
            .failures
            .iter()
            .all(|failure| failure.base_result == BaseResult::Unknown)
    );
}

#[test]
fn azure_wait_compares_build_failures_with_the_latest_pipeline_run_on_the_target_branch() {
    let tools = failed_azure_watch_tools();
    let waited = Hosts::new(&tools)
        .watch(
            AZURE_PR,
            &Options::default(),
            &ImmediateClock,
            &mut |_| {},
            &mut |_| {},
        )
        .unwrap();
    // Builds 42 and 44 have a pipeline run on the base; 43 cannot be read, 45 is past the lookup cap,
    // and a posted status has no pipeline.
    assert_eq!(
        waited
            .failures
            .iter()
            .map(|failure| failure.base_result)
            .collect::<Vec<_>>(),
        [
            BaseResult::Failing,
            BaseResult::Failing,
            BaseResult::Unknown,
            BaseResult::Passing,
            BaseResult::Unknown,
            BaseResult::Unknown
        ]
    );
    let calls = tools.calls.borrow();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.starts_with("az pipelines runs list"))
            .count(),
        2
    );
}

/// Scripts a mix of failed, duplicate, inaccessible, canceled and posted checks.
fn failed_azure_watch_tools() -> Script {
    let mut azure = AzureWatch::new(&[("External scan", "fail")]);
    let rejected = |name: &str, build_id: u64| {
        let mut policy = azure_policy(name, "2026-01-01T00:00:01Z");
        policy["status"] = json!("rejected");
        policy["context"] = json!({"buildId": build_id});
        policy
    };
    azure.policies = json!([
        rejected("Compile", 42),
        rejected("Compile again", 42),
        rejected("Integration", 43),
        rejected("Package", 44),
        rejected("Publish", 45),
        rejected("Cancelled build", 46),
    ]);
    azure.iteration_statuses["value"][0]["targetUrl"] =
        json!("https://dev.azure.com/org/Proj/_build/results?buildId=47");

    Script {
        answer: Box::new(move |call, args| {
            let output = if call.contains("--area build ") {
                failed_azure_log_output(call, args)
            } else if call.starts_with("az pipelines runs list") {
                let result = if call.contains("--pipeline-ids 7 ") {
                    "failed"
                } else {
                    "succeeded"
                };
                assert!(call.contains("--branch refs/heads/develop "), "{call}");
                // Without the status filter Azure returns the newest run, which has no result yet.
                if call.contains("--status completed ") {
                    success(json!([{"result": result}]).to_string())
                } else {
                    success(json!([{"status": "inProgress"}]).to_string())
                }
            } else if call.starts_with("az pipelines runs show") {
                let result = if call.contains("--id 46 ") {
                    "canceled"
                } else {
                    "failed"
                };
                success(json!({"status": "completed", "result": result}).to_string())
            } else {
                success(azure.print(call))
            };
            Ok(output)
        }),
        calls: RefCell::new(Vec::new()),
    }
}

/// A fully completed set of checks should never require waiting for another poll.
struct ImmediateClock;

impl Clock for ImmediateClock {
    fn elapsed(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }

    fn sleep(&self, duration: std::time::Duration) {
        panic!("watch waited {duration:?} despite all checks being complete");
    }
}

fn success(stdout: String) -> ToolOutput {
    ToolOutput {
        code: Some(0),
        stdout,
        stderr: String::new(),
    }
}

/// A build lookup for an inaccessible log or for a failed task with a large log.
fn failed_azure_log_output(call: &str, args: &[&str]) -> ToolOutput {
    if call.contains("buildId=43 ") {
        return ToolOutput {
            code: Some(1),
            stdout: String::new(),
            stderr: "Access denied".into(),
        };
    }
    if call.contains("--resource builds ") {
        let definition = if call.contains("buildId=42 ") { 7 } else { 8 };
        return success(json!({"definition": {"id": definition}}).to_string());
    }
    let long_line = call.contains("buildId=42 ");
    assert!(
        long_line || call.contains("buildId=44 "),
        "unexpected build log request {call}"
    );
    let value = if call.contains("--resource timeline ") {
        json!({"records": [
            {"type": "Job", "result": "failed", "log": {"id": 2}},
            {"type": "Task", "result": "succeeded", "log": {"id": 5}},
            {"type": "Task", "result": "failed", "log": {"id": 8}}
        ]})
    } else if call.contains("--resource logs ") && call.contains(" logId=8 ") {
        assert!(
            call.contains(
                "--query-parameters startLine=161 endLine=200 --accept-media-type text/plain "
            ),
            "{call}"
        );
        let mut lines: Vec<_> = (0..=40).map(|line| format!("output {line}")).collect();
        if long_line {
            lines[40] = format!("{} compiler exited with code 1", "🦀".repeat(1500));
        }
        let file = args
            .windows(2)
            .find(|pair| pair[0] == "--out-file")
            .map(|pair| pair[1])
            .expect("request must name an output file");
        std::fs::write(file, format!("{}\r\n", lines.join("\r\n")))
            .expect("Azure CLI fixture must write the task log");
        return success(String::new());
    } else {
        assert!(
            call.contains("--resource logs ") && !call.contains("logId="),
            "{call}"
        );
        json!({"value": [{"id": 2, "lineCount": 300}, {"id": 8, "lineCount": 200}]})
    };
    success(value.to_string())
}

/// Git reaches a remote only over HTTP(S) or ssh, so a local path, `file://` or `ext::` remote is refused before
/// anything runs.
#[test]
fn real_git_reaches_remotes_only_over_http_or_ssh() {
    let dir = tempfile::tempdir().unwrap();
    // Keep the user's system and global git config out; the file named here never exists.
    let isolated = |command: &mut Command| {
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", dir.path().join("no-such-gitconfig"));
    };
    let bare = dir.path().join("bare.git");
    let mut init = Command::new("git");
    init.args(["init", "--bare", "--quiet"]).arg(&bare);
    isolated(&mut init);
    assert!(init.status().unwrap().success());
    let remote = bare.display().to_string();
    let args = ["ls-remote", "--", remote.as_str(), "refs/pull/7/head"];

    // Without the limits the same read of the empty repository succeeds, so a failure below is the refusal.
    let mut plain = Command::new("git");
    plain.args(args);
    isolated(&mut plain);
    let plain = output(&mut plain).unwrap();
    assert_eq!(plain.code, Some(0), "{plain:?}");

    let mut limited = git_command(&args);
    isolated(&mut limited);
    let limited = output(&mut limited).unwrap();
    assert_ne!(limited.code, Some(0), "{limited:?}");
}

/// Windows starts only `.exe` files for a bare name, so `fj` is started by the launcher found on `PATH`.
#[cfg(windows)]
#[test]
fn fj_starts_a_cmd_launcher_found_on_path() {
    let bin = tempfile::tempdir().unwrap();
    std::fs::write(
        bin.path().join("fj.cmd"),
        "@echo off\r\necho fake fj %*\r\n",
    )
    .unwrap();
    let program = crate::program::program_in("fj", &bin.path().as_os_str().to_os_string());
    assert_eq!(program.parent(), Some(bin.path()), "{}", program.display());
    let output = run_fj(&program, None, &["--host=codeberg.org", "whoami"]).unwrap();
    assert_eq!(output.code, Some(0), "{output:?}");
    assert!(output.stdout.contains("fake fj"), "{}", output.stdout);
    assert!(output.stdout.contains("whoami"), "{}", output.stdout);
}
