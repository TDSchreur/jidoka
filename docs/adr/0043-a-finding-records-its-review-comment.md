---
status: accepted
---

# A Finding records its review comment

A `review` Finding named the pull request comment it came from only inside its text, as a key in parentheses that [`jidoka-pr-watch`](../../skills/jidoka-pr-watch/SKILL.md) and Finish built and searched for themselves. Whether a comment was already a Finding depended on an agent reading text, and Jidoka could not tell which comment to answer once the Finding was fixed. We decided that a Finding carries its review comment as a structured field: `jidoka run update <id> --finding review <location> <text> --review-comment <link>` (and `review_comment` in the update API). Jidoka accepts only links to one comment: a GitHub pull request URL with `#discussion_r<id>`, `#issuecomment-<id>` or `#pullrequestreview-<id>`, or an Azure DevOps pull request URL with `?discussionId=<thread>&commentId=<comment>`, on the run's recorded pull request. It normalises the link to a key (the pull request key `run find` uses, plus the comment's kind and id) and records nothing for a comment that is already a Finding on the run, naming the Finding that has it, without failing the update. The run record keeps `review_comment: { url, replied_at, answered_at, answer_error }`; the last three record whether Jidoka replied to the comment and answered it (replied and resolved) after the fix was pushed.

We also decided that Jidoka answers the comments of fixed Findings itself, in `jidoka pr open`, the step Finish already runs after a Rework, so no new command is needed. After a successful push (and the new description), it answers each `fixed` Finding whose review comment is not answered and whose fix commit is in the pushed head with one line, `Fixed in <short sha>: <Finding text>`, the text as a code span because it can repeat a comment anyone may write. A GitHub review thread comment gets a reply in its thread (found from the comment id) and the thread is resolved; an Azure DevOps thread gets a reply and the status `fixed`; a GitHub conversation comment or review body, which cannot be resolved, gets one pull request comment that links it. The reply and the resolve are two `PrHost` calls, so both hosts are answered the same way and a posted reply is recorded (`replied_at`) even when the resolve fails, which a retry then does alone. Success sets `answered_at`; a failure sets `answer_error`, prints a warning and does not fail the command, because the push and the description already happened. The outcome reaches the run in the pull request report `pr open` already sends, so a second `pr open` answers only what is left. Only a running run's comments are answered: a run that is blocked or done does not take that report, and an answer it does not record would be given again. For such a run `pr open` warns about each comment it left, with the run's status. Dismissed and deferred Findings are still answered by the agent, with the reason.

## Considered Options

- **Keep the key in the text.** Rejected: de-duplication stays an agent's text search, and nothing can answer the comment later.
- **Fail the update on a known comment.** Rejected: one update may mix new and known comments, and a watcher that sees the same comment again is not an error.
- **Accept any URL.** Rejected: a thread link on Azure DevOps names no single comment, and a query or fragment Jidoka does not understand could carry a secret.
- **Let the agent answer fixed comments in Finish.** Rejected: it needs host calls the agent writes itself on each host, and nothing records which comments were answered, so a second pass may answer twice or not at all.
- **A separate `jidoka pr answer` command.** Rejected: Finish already runs `pr open` right after a Rework's fixes are pushed, which is the only moment the answer is true, and one more command is one more step to forget.
- **Answer before the push.** Rejected: a reply naming a commit reviewers cannot see yet, or one that never gets pushed, is wrong.

## Consequences

- Findings whose key is only in their text are not migrated. They are not matched by key, so a watcher may record such a comment once more. This is a breaking change on 0.x.
- A `review` Finding with a review comment needs the run's pull request to be recorded first.
- The `run update` response gains `notes` for what it left out; `run update` prints them.
- `jidoka pr open` posts to the pull request and resolves review threads; its `--json` output gains `review_replies`. An answer whose record fails to reach the run (the server is down after the reply) can be given twice on the next `pr open`.
- The update API takes `review_answers: [{ id, replied, error }]`, which `pr open` sends to record the answers.
