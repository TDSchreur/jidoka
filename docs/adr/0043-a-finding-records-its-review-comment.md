---
status: accepted
---

# A Finding records its review comment

A `review` Finding named the pull request comment it came from only inside its text, as a key in parentheses that `jidoka-pr-watch` and Finish built and searched for themselves. Whether a comment was already a Finding depended on an agent reading text, and Jidoka could not tell which comment to answer once the Finding was fixed. We decided that a Finding carries its review comment as a structured field: `jidoka run update <id> --finding review <location> <text> --review-comment <link>` (and `review_comment` in the update API). Jidoka accepts only links to one comment: a GitHub pull request URL with `#discussion_r<id>`, `#issuecomment-<id>` or `#pullrequestreview-<id>`, or an Azure DevOps pull request URL with `?discussionId=<thread>&commentId=<comment>`, on the run's recorded pull request. It normalises the link to a key (the pull request key `run find` uses, plus the comment's kind and id) and records nothing for a comment that is already a Finding on the run, naming the Finding that has it, without failing the update. The run record keeps `review_comment: { url, answered_at, answer_error }`; the last two record whether Jidoka answered the comment after the fix was pushed.

## Considered Options

- **Keep the key in the text.** Rejected: de-duplication stays an agent's text search, and nothing can answer the comment later.
- **Fail the update on a known comment.** Rejected: one update may mix new and known comments, and a watcher that sees the same comment again is not an error.
- **Accept any URL.** Rejected: a thread link on Azure DevOps names no single comment, and a query or fragment Jidoka does not understand could carry a secret.

## Consequences

- Findings whose key is only in their text are not migrated. They are not matched by key, so a watcher may record such a comment once more. This is a breaking change on 0.x.
- A `review` Finding with a review comment needs the run's pull request to be recorded first.
- The `run update` response gains `notes` for what it left out; `run update` prints them.
