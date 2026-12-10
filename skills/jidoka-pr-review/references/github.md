# GitHub commands

Commands for [jidoka-pr-review](../SKILL.md) on GitHub, using the `gh` CLI signed in as the user. They work the same in Bash and PowerShell. Pass every body and GraphQL query through a file (`--input`, `-F name=@file`) in a temporary directory outside the repository, and delete the files afterwards.

## Who and where

- Host: the `host` that `jidoka pr host --json` prints (`github.com`, a `*.ghe.com` host or a GitHub Enterprise Server host). Every `gh api` call below passes `--hostname <host>`; `gh pr` commands read the host from the git remote. When `gh auth status --hostname <host>` shows the user is not signed in, tell them to run `gh auth login --hostname <host>` and stop.
- Signed-in user: `gh api --hostname <host> user --jq .login`
- Repository: the `owner` and `repository` that `jidoka pr host --json` prints

## List pull requests

```sh
gh pr list --state open --limit 100 --json number,title,url,author,isDraft,createdAt,additions,deletions,changedFiles,reviewRequests,headRefName,headRefOid,baseRefName
```

Drop entries with `isDraft: true` and those whose `author.login` is the user. The user is a requested reviewer when `reviewRequests` holds their login (or a team they are in; `gh pr list --search "review-requested:@me"` answers that directly).

## Read one

```sh
gh pr view <number> --json number,title,body,url,state,isDraft,author,baseRefName,headRefName,headRefOid,files,closingIssuesReferences,statusCheckRollup,reviews,comments
git fetch origin <base> pull/<number>/head:refs/remotes/review/pr-<number>
git diff --stat origin/<base>...review/pr-<number>
git diff origin/<base>...review/pr-<number> -- <path>
git show review/pr-<number>:<path>
git grep -n <symbol> review/pr-<number>
```

The scratch ref works for pull requests from forks too. Delete it when done: `git update-ref -d refs/remotes/review/pr-<number>`.

`gh pr view` fails with "Could not resolve to a PullRequest" when the number is an issue; `gh issue view <n> --json title,state,closedByPullRequestsReferences` then shows it and the pull requests that closed it. Linked issues: `gh issue view <n> --json title,body`. Existing inline review comments: `gh api --hostname <host> repos/<owner>/<name>/pulls/<number>/comments --paginate`.

## Earlier review

```sh
gh api --hostname <host> repos/<owner>/<name>/pulls/<number>/reviews --paginate
```

Keep the reviews whose `user.login` is the user and whose `state` is not `PENDING` (an unsubmitted draft). None means a first review. Otherwise the newest by `submitted_at` is the last review, and its `commit_id` is the last reviewed commit.

The user's threads come from GraphQL. Save this query as `threads.graphql`:

```graphql
query($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      reviewThreads(first: 50, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes {
          id
          isResolved
          isOutdated
          path
          line
          originalLine
          opener: comments(first: 1) { nodes { author { login } body url } }
          latest: comments(last: 20) { nodes { author { login } body createdAt } }
        }
      }
    }
  }
}
```

```sh
gh api --hostname <host> graphql -F query=@threads.graphql -f owner=<owner> -f name=<name> -F number=<number>
```

Page with `-f after=<endCursor>` while `hasNextPage` is true. The user's earlier threads are those with `isResolved: false` whose `opener` comment's author is the user. `line` is `null` on an outdated thread; `originalLine` is where it was written.

Reply to a thread (body in `reply.md`), saving the mutation as `reply.graphql`:

```graphql
mutation($thread: ID!, $body: String!) {
  addPullRequestReviewThreadReply(input: {pullRequestReviewThreadId: $thread, body: $body}) {
    comment { url }
  }
}
```

```sh
gh api --hostname <host> graphql -F query=@reply.graphql -f thread=<thread-id> -F body=@reply.md
```

Resolve an addressed thread, saving the mutation as `resolve.graphql`:

```graphql
mutation($thread: ID!) {
  resolveReviewThread(input: {threadId: $thread}) {
    thread { isResolved }
  }
}
```

```sh
gh api --hostname <host> graphql -F query=@resolve.graphql -f thread=<thread-id>
```

## Post the review

Write `review.json` (in a temp directory outside the repository):

```json
{
  "commit_id": "<headRefOid>",
  "event": "COMMENT",
  "body": "<summary comment>",
  "comments": [
    {"path": "src/app.ts", "line": 42, "side": "RIGHT", "body": "<comment>"},
    {"path": "src/app.ts", "start_line": 50, "line": 54, "side": "RIGHT", "body": "<comment on lines 50-54>"}
  ]
}
```

```sh
gh api --hostname <host> repos/<owner>/<name>/pulls/<number>/reviews --method POST --input review.json
```

`line` is the line number in the new file and must be inside a diff hunk (the skill checks this before the draft); otherwise GitHub rejects the whole review with 422 "Line could not be resolved". Then move that comment into `body` and post again. A code suggestion is a fenced block with the language `suggestion` holding the replacement lines. The response's `html_url` is the review link.
