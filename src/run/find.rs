//! `jidoka run find --pr <url>`: names the unfinished run that recorded a pull request.

use crate::cli::{Output, usage_error};
use crate::run::inspect::{shown, status_name};
use crate::run::{Run, RunStatus, Stage};
use percent_encoding::percent_decode_str;
use serde::Serialize;

/// `jidoka run find --pr <url> [--json]`.
pub(crate) struct FindCommand;

/// The run that owns a pull request, as `run find` shows it.
#[derive(Serialize)]
pub(crate) struct Owner {
    id: String,
    title: String,
    stage: Stage,
    status: RunStatus,
}

/// What `run find --json` prints: `found` tells a found run from none.
#[derive(Serialize)]
struct Found<'a> {
    found: bool,
    #[serde(flatten)]
    owner: Option<&'a Owner>,
}

impl crate::cli::Command for FindCommand {
    /// The pull request URL, and whether to print JSON.
    type Options = (String, bool);
    type Outcome = Option<Owner>;

    fn parse(words: &[&str]) -> Result<Self::Options, Box<dyn std::error::Error>> {
        let (url, json) = match words {
            ["--pr", url] => (url, false),
            ["--pr", url, "--json"] | ["--json", "--pr", url] => (url, true),
            _ => return Err(usage_error("Invalid arguments.").into()),
        };
        if url.trim().is_empty() || url.starts_with('-') {
            return Err(usage_error("Invalid arguments.").into());
        }
        Ok(((*url).to_owned(), json))
    }

    fn run((url, _): &Self::Options) -> Result<Self::Outcome, Box<dyn std::error::Error>> {
        let runs = crate::client::fetch_runs(&crate::client::address()?)?;
        Ok(owner(runs, url))
    }

    fn render(
        &(_, json): &Self::Options,
        owner: Self::Outcome,
    ) -> Result<Output, Box<dyn std::error::Error>> {
        let found = Found {
            found: owner.is_some(),
            owner: owner.as_ref(),
        };
        Ok(Output::json_or_text(json, &found, || match &owner {
            Some(owner) => format!(
                "Run {} owns this pull request: stage {}, status {}\n  {}\n",
                owner.id,
                owner.stage.name(),
                status_name(owner.status),
                shown(&owner.title)
            ),
            None => "No unfinished run recorded this pull request.\n".to_string(),
        })?)
    }
}

/// The unfinished run that recorded pull request `url`; the most recently updated one when several did.
fn owner(runs: Vec<Run>, url: &str) -> Option<Owner> {
    let wanted = pull_request_key(url);
    runs.into_iter()
        .filter(|run| run.status != RunStatus::Done)
        .filter(|run| {
            run.pr
                .as_deref()
                .is_some_and(|pr| pull_request_key(pr) == wanted)
        })
        .max_by_key(|run| run.updated_at)
        .map(|run| Owner {
            id: run.id,
            title: run.title,
            stage: run.stage,
            status: run.status,
        })
}

/// The parts of a pull request URL that name the pull request, so two spellings of one compare equal.
///
/// Scheme, user name, query, fragment, empty segments (a trailing slash), percent escapes and letter case
/// are ignored, since GitHub and Azure Repos ignore case in these names. A page of the pull request, such as
/// `/files`, is cut back to it, and a legacy `<org>.visualstudio.com` URL reads as `dev.azure.com/<org>`.
pub(crate) fn pull_request_key(url: &str) -> Vec<String> {
    let page = url.trim().split(['?', '#']).next().unwrap_or_default();
    let lower = page.to_ascii_lowercase();
    let rest = ["https://", "http://"]
        .iter()
        .find_map(|scheme| lower.strip_prefix(scheme).map(|_| &page[scheme.len()..]))
        .unwrap_or(page);
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or(authority)
        .to_ascii_lowercase();
    let mut segments: Vec<String> = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(|segment| {
            percent_decode_str(segment)
                .decode_utf8_lossy()
                .to_lowercase()
        })
        .collect();
    let mut key = match host.strip_suffix(".visualstudio.com") {
        Some(organization) => {
            if segments.first().is_some_and(|s| s == "defaultcollection") {
                segments.remove(0);
            }
            vec!["dev.azure.com".to_string(), organization.to_string()]
        }
        None => vec![host.strip_prefix("www.").unwrap_or(&host).to_string()],
    };
    key.extend(segments);
    let number =
        |segment: &String| !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit());
    if let Some(at) = (0..key.len().saturating_sub(1))
        .rev()
        .find(|&at| matches!(key[at].as_str(), "pull" | "pullrequest") && number(&key[at + 1]))
    {
        key.truncate(at + 2);
    }
    key
}
