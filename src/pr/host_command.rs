//! `jidoka pr host`: names the pull request host of origin, so skills read it instead of parsing the URL.

use crate::{
    cli::{Command, Output, parse_json_flag},
    pr::host::{Host, detect_host, remote_host, remote_owner_repo, unknown_origin},
};
use serde::Serialize;
use std::{error::Error, path::Path};

/// The pull request host of origin and the repository it names.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "provider", rename_all = "lowercase")]
pub(crate) enum Described {
    GitHub {
        host: String,
        owner: String,
        repository: String,
        origin: String,
    },
    Azure {
        organization: String,
        project: String,
        repository: String,
        origin: String,
    },
    Forgejo {
        host: String,
        owner: String,
        repository: String,
        origin: String,
    },
}

/// Describes the host of the repository `git` answers for.
///
/// `git` answers a read-only git question in the repository, or `None` when git fails.
///
/// # Errors
///
/// Returns what to fix when origin is missing, its host is unknown (GitHub Enterprise Server and Forgejo
/// servers other than codeberg.org need `jidoka.prProvider`), or it does not name one repository.
pub(crate) fn describe(git: &dyn Fn(&[&str]) -> Option<String>) -> Result<Described, String> {
    let origin = detect_host(git).map_err(|problem| problem.0)?;
    let shown = without_credentials(&origin.url);
    match origin.host {
        Host::Unknown => Err(unknown_origin().0),
        Host::Azure(repo) => Ok(Described::Azure {
            organization: repo.organization,
            project: repo.project,
            repository: repo.repository,
            origin: shown,
        }),
        Host::Forgejo(repo) => Ok(Described::Forgejo {
            host: repo.host,
            owner: repo.owner,
            repository: repo.repository,
            origin: shown,
        }),
        Host::GitHub => {
            let named = remote_host(&origin.url).zip(remote_owner_repo(&origin.url));
            let Some((host, (owner, repository))) = named else {
                return Err(format!(
                    "Cannot read the host, owner and repository from origin {shown}; use a URL like https://<host>/<owner>/<repository>."
                ));
            };
            Ok(Described::GitHub {
                host,
                owner: owner.to_owned(),
                repository: repository.to_owned(),
                origin: shown,
            })
        }
    }
}

/// `url` without the user and password of an HTTP(S) remote, which never belong in output.
fn without_credentials(url: &str) -> String {
    for scheme in ["https://", "http://"] {
        if let Some(rest) = url.strip_prefix(scheme)
            && let Some((authority, path)) = rest.split_once('/')
        {
            let host = authority.rsplit('@').next().unwrap_or(authority);
            return format!("{scheme}{host}/{path}");
        }
    }
    url.to_owned()
}

fn render(described: &Described) -> String {
    match described {
        Described::GitHub {
            host,
            owner,
            repository,
            origin,
        } => format!(
            "provider: github\nhost: {host}\nowner: {owner}\nrepository: {repository}\norigin: {origin}\n"
        ),
        Described::Azure {
            organization,
            project,
            repository,
            origin,
        } => format!(
            "provider: azure\norganization: {organization}\nproject: {project}\nrepository: {repository}\norigin: {origin}\n"
        ),
        Described::Forgejo {
            host,
            owner,
            repository,
            origin,
        } => format!(
            "provider: forgejo\nhost: {host}\nowner: {owner}\nrepository: {repository}\norigin: {origin}\n"
        ),
    }
}

/// `jidoka pr host [--json]`: prints the provider of origin in the current directory's repository.
pub(crate) struct HostCommand;

impl Command for HostCommand {
    /// Whether to print JSON.
    type Options = bool;
    type Outcome = Described;

    fn parse(words: &[&str]) -> Result<bool, Box<dyn Error>> {
        Ok(parse_json_flag(words)?)
    }

    fn run(_: &bool) -> Result<Described, Box<dyn Error>> {
        let git = |args: &[&str]| crate::git::run(Path::new("."), args).ok();
        Ok(describe(&git)?)
    }

    fn render(&json: &bool, described: Described) -> Result<Output, Box<dyn Error>> {
        Ok(Output::json_or_text(json, &described, || {
            render(&described)
        })?)
    }
}

#[cfg(test)]
mod tests;
