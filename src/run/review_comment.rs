//! The review comment a `review` Finding came from: a link to one comment on the run's pull request.

use super::find::pull_request_key;
use serde::{Deserialize, Serialize};

/// The links `--review-comment` accepts, for the message that refuses any other.
const ACCEPTED_FORMS: &str = "use a GitHub pull request URL ending in #discussion_r<id>, #issuecomment-<id> or #pullrequestreview-<id>, or an Azure DevOps pull request URL ending in ?discussionId=<thread-id>&commentId=<comment-id>";

/// The review comment a Finding came from, and whether Jidoka answered it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct ReviewComment {
    /// The link as it was given.
    pub(crate) url: String,
    /// When Jidoka posted its reply; set before the comment is resolved, so a retry only resolves it.
    #[serde(default)]
    pub(crate) replied_at: Option<u64>,
    /// When Jidoka answered the comment, replied and resolved; empty until it did.
    #[serde(default)]
    pub(crate) answered_at: Option<u64>,
    /// Why the last answer failed.
    #[serde(default)]
    pub(crate) answer_error: Option<String>,
}

impl ReviewComment {
    /// A comment that is not answered yet.
    pub(crate) fn new(url: String) -> Self {
        Self {
            url,
            replied_at: None,
            answered_at: None,
            answer_error: None,
        }
    }
}

/// One comment on one pull request, as its link names it, so two spellings of one link compare equal.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CommentLink {
    /// The pull request, as [`pull_request_key`] names it.
    pub(crate) pull_request: Vec<String>,
    pub(crate) comment: Comment,
}

/// Which comment of the pull request a link names.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Comment {
    /// A comment in a GitHub review thread: `#discussion_r<id>`.
    GitHubThread(u64),
    /// A GitHub conversation comment: `#issuecomment-<id>`.
    GitHubConversation(u64),
    /// The body of a GitHub review: `#pullrequestreview-<id>`.
    GitHubReview(u64),
    /// A comment in an Azure DevOps thread: `?discussionId=<thread>&commentId=<comment>`.
    AzureThread { thread: u64, comment: u64 },
}

impl CommentLink {
    /// Reads a review comment link, or says which forms are accepted.
    ///
    /// # Errors
    ///
    /// Returns a message naming the accepted forms when `url` is not a link to one pull request comment.
    pub(crate) fn parse(url: &str) -> Result<Self, String> {
        let unknown = || {
            format!(
                "Review comment {url:?} is not a link to one pull request comment; {ACCEPTED_FORMS}"
            )
        };
        let (rest, fragment) = match url.split_once('#') {
            Some((rest, fragment)) => (rest, Some(fragment)),
            None => (url, None),
        };
        // An absolute URL has no fragment, so only the part before it is checked here; the fragment is read below.
        super::check_http_url_with("Review comment", rest, true)?;
        let query = rest.split_once('?').map(|(_, query)| query);
        let pull_request = pull_request_key(url);
        let [.., kind, number] = pull_request.as_slice() else {
            return Err(unknown());
        };
        if id(number).is_none() {
            return Err(unknown());
        }
        // `/pulls/<number>` is a Forgejo pull request, whose comments Jidoka cannot answer.
        if kind == "pulls" {
            return Err(format!(
                "Review comment {url:?} is on a Forgejo pull request; replying to and resolving review comments is not supported on Forgejo yet (ADR-0055), so record the Finding without --review-comment"
            ));
        }
        let comment = match (kind.as_str(), query, fragment) {
            ("pull", None, Some(fragment)) => github_comment(fragment),
            ("pullrequest", Some(query), None) => azure_comment(query),
            _ => None,
        }
        .ok_or_else(unknown)?;
        Ok(Self {
            pull_request,
            comment,
        })
    }
}

/// A comment id: digits only.
fn id(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn github_comment(fragment: &str) -> Option<Comment> {
    let fragment = fragment.to_ascii_lowercase();
    if let Some(number) = fragment.strip_prefix("discussion_r") {
        return id(number).map(Comment::GitHubThread);
    }
    if let Some(number) = fragment.strip_prefix("issuecomment-") {
        return id(number).map(Comment::GitHubConversation);
    }
    id(fragment.strip_prefix("pullrequestreview-")?).map(Comment::GitHubReview)
}

/// `discussionId` and `commentId` in any order and letter case, and nothing else.
fn azure_comment(query: &str) -> Option<Comment> {
    let (mut thread, mut comment) = (None, None);
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=')?;
        let slot = match name.to_ascii_lowercase().as_str() {
            "discussionid" => &mut thread,
            "commentid" => &mut comment,
            _ => return None,
        };
        if slot.replace(id(value)?).is_some() {
            return None;
        }
    }
    Some(Comment::AzureThread {
        thread: thread?,
        comment: comment?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PR: &str = "https://github.com/o/r/pull/7";
    const AZURE: &str = "https://dev.azure.com/org/project/_git/repo/pullrequest/12";

    fn comment(url: &str) -> Comment {
        CommentLink::parse(url).unwrap().comment
    }

    #[test]
    fn reads_each_accepted_form() {
        assert_eq!(
            comment(&format!("{PR}#discussion_r11")),
            Comment::GitHubThread(11)
        );
        assert_eq!(
            comment(&format!("{PR}#issuecomment-12")),
            Comment::GitHubConversation(12)
        );
        assert_eq!(
            comment(&format!("{PR}#pullrequestreview-13")),
            Comment::GitHubReview(13)
        );
        assert_eq!(
            comment(&format!("{AZURE}?commentId=2&discussionId=5")),
            Comment::AzureThread {
                thread: 5,
                comment: 2
            }
        );
    }

    #[test]
    fn spellings_of_one_comment_compare_equal() {
        let link = CommentLink::parse(&format!("{PR}#discussion_r11")).unwrap();
        for other in [
            "http://www.GitHub.com/O/R/pull/7/files#discussion_r11",
            "https://github.com/o/r/pull/7/#discussion_r11",
        ] {
            assert_eq!(CommentLink::parse(other).unwrap(), link, "{other}");
        }
        let azure = CommentLink::parse(&format!("{AZURE}?discussionId=5&commentId=2")).unwrap();
        let legacy = "https://org.visualstudio.com/DefaultCollection/project/_git/repo/pullrequest/12?DiscussionId=5&commentid=2";
        assert_eq!(CommentLink::parse(legacy).unwrap(), azure);
    }

    #[test]
    fn refuses_other_forms_with_the_accepted_ones() {
        for url in [
            PR.to_string(),
            format!("{PR}#discussion_rx"),
            format!("{PR}?x=1#discussion_r11"),
            "https://github.com/o/r/issues/7#issuecomment-1".into(),
            format!("{AZURE}?discussionId=5"),
            format!("{AZURE}?discussionId=5&commentId=2&token=x"),
            format!("{AZURE}?discussionId=5&commentId=2#x"),
            "not a url".into(),
        ] {
            let error = CommentLink::parse(&url).unwrap_err();
            assert!(error.contains("Review comment"), "{url}: {error}");
        }
        let error = CommentLink::parse(PR).unwrap_err();
        assert!(error.contains("#pullrequestreview-<id>"), "{error}");
    }

    #[test]
    fn refuses_a_forgejo_comment_as_not_supported() {
        let error =
            CommentLink::parse("https://codeberg.org/o/r/pulls/7#issuecomment-12").unwrap_err();
        assert!(
            error.contains("not supported on Forgejo yet (ADR-0055)"),
            "{error}"
        );
    }
}
