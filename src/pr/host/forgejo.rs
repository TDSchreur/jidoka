//! Forgejo repositories: codeberg.org, or a server chosen with `git config jidoka.prProvider forgejo`
//! (ADR-0055). Jidoka reaches them with forgejo-cli (`fj`).

use super::{ToolProblem, github::owner_repo, github::split_remote};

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
    /// Returns a problem when `remote` does not name one repository, or `server` is not an http(s) address.
    pub(crate) fn from_remote(remote: &str, server: Option<&str>) -> Result<Self, ToolProblem> {
        let (origin_host, path) = split_remote(remote).ok_or_else(unreadable)?;
        let (owner, repository) = owner_repo(path).ok_or_else(unreadable)?;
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
    let authority = rest.split('/').next().unwrap_or_default();
    // A user name, password, query or space does not belong in the address `fj` is given.
    if address.contains(['?', '#', ' ']) || authority.contains('@') {
        return Err(invalid());
    }
    let host = authority.split(':').next().unwrap_or_default();
    if host.is_empty() {
        return Err(invalid());
    }
    Ok(host.to_ascii_lowercase())
}
