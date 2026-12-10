# GitHub commands

Commands for [jidoka-pr-watch](../SKILL.md) on GitHub, using the `gh` CLI signed in as the user. They work the same in Bash and PowerShell. Pass every comment body, JSON body and GraphQL query through a file (`--body-file`, `--input`, `-F name=@file`) instead of inline quoting, because multi-line text and quotes break differently in each shell. Write those files to a temporary directory outside the repository (`mktemp -d` on Linux, `$env:TEMP` on Windows) and delete them afterwards.

## Who and where

- Host: the `host` that `jidoka pr host --json` prints (`github.com`, a `*.ghe.com` host or a GitHub Enterprise Server host). Every `gh api` call below passes `--hostname <host>`; `gh pr` commands read the host from the git remote. When `gh auth status --hostname <host>` shows the user is not signed in, tell them to run `gh auth login --hostname <host>` and stop.
- Signed-in user: `gh api --hostname <host> user --jq .login`.
- Repository: the `owner` and `repository` that `jidoka pr host --json` prints.

## Watched pull requests

```sh
gh pr list --author @me --state open --limit 100 --json number,url,isDraft,headRefName,headRefOid,baseRefName,mergeable,mergeStateStatus,isCrossRepository,headRepositoryOwner,headRepository
```

Drop entries with `isDraft: true`. `url` is the pull request's web URL. `mergeable` is `CONFLICTING` for a merge conflict; `UNKNOWN` means GitHub is still computing it, so check again next pass instead of rebasing. For `isCrossRepository: true`, the branch lives in `<headRepositoryOwner.login>/<headRepository.name>`: fetch and push with that repository's URL instead of `origin`.

## Review threads

Save this query as `threads.graphql`:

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
          comments(last: 50) {
            nodes { author { login __typename } body createdAt url }
          }
        }
      }
    }
  }
}
```

```sh
gh api --hostname <host> graphql -F query=@threads.graphql -f owner=<owner> -f name=<name> -F number=<number>
```

Page with `-f after=<endCursor>` while `hasNextPage` is true. Keep threads with `isResolved: false`. `comments(last: 50)` returns the newest comments, so the last node is always the latest comment, even on a longer thread; an `author.__typename` of `Bot` marks a bot. Each comment's `url` (ending in `#discussion_r<id>`) links to that one comment and is its `--review-comment` link for a Finding on a run that owns the pull request.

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

Resolve a fixed thread, saving the mutation as `resolve.graphql`:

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

## Conversation comments and review bodies

```sh
gh pr view <number> --json comments
gh api --hostname <host> repos/<owner>/<name>/pulls/<number>/reviews --paginate
```

`comments` are the top-level conversation; each review carries its `body`, `state`, `user.login` and `submitted_at`. Ignore reviews with an empty body: their content is in the review threads above. Neither can be resolved. A conversation comment's `url` (ending in `#issuecomment-<id>`) is its `--review-comment` link for a Finding, and so is a review's `html_url` (ending in `#pullrequestreview-<id>`). Answer one with:

```sh
gh pr comment <number> --body-file reply.md
```

## Ask for another look

Each reviewer's latest review is the newest entry for their `user.login` in the reviews list above; `state` `CHANGES_REQUESTED` means it still asks for changes. Leave out bots (`user.type` `Bot`). Write `reviewers.json` holding `{"reviewers": ["<login>", "<login>"]}` and re-request their review:

```sh
gh api --hostname <host> repos/<owner>/<name>/pulls/<number>/requested_reviewers --method POST --input reviewers.json
```

This works for a reviewer who already reviewed: it asks them again.

## Failing checks

```sh
gh pr checks <number> --json name,bucket,link,workflow
```

`bucket` `fail` is a failed check; `pending` is not finished yet, and `cancel` is reported, not fixed. For a GitHub Actions check, `link` is `https://<host>/<owner>/<name>/actions/runs/<run-id>/job/<job-id>`; read the failed steps' log with:

```sh
gh run view <run-id> --repo <host>/<owner>/<name> --log-failed
```

A check from another service links elsewhere and has no log here: follow its link only to read, and report it when you cannot tell what failed.

The base branch's latest results, to see whether the same check fails there too:

```sh
gh api --hostname <host> repos/<owner>/<name>/commits/<base>/check-runs --method GET -f per_page=100
gh api --hostname <host> repos/<owner>/<name>/commits/<base>/status
```

Match the check by `check_runs[].name` (its `conclusion` `failure` or `timed_out` means it fails there) or by `statuses[].context` (`state` `failure` or `error`). No result for the check on the base means you cannot tell, so it does not count as failing there.

## Update a behind branch

GitHub's `update-branch` call is not used: Azure DevOps has none, so both hosts use the local merge in "Update behind branches". Push with `git push origin HEAD:<branch>` (to the fork's URL for a cross-repository pull request).

## Merge

Merge-ready needs `mergeStateStatus` `CLEAN` from the list above (`BLOCKED`, `UNSTABLE`, `DIRTY`, `BEHIND` and `UNKNOWN` are not ready), and no failing or pending check, because a repository without branch protection reports `CLEAN` while checks still run:

```sh
gh pr checks <number> --json name,bucket
```

Every `bucket` must be `pass` (or `skipping`). Exit code 8 means checks are pending. A failing check blocks the merge even when it is not required. A repository without checks makes the command fail with "no checks reported": that is not a failure, so let `mergeStateStatus` decide. `BEHIND` means the base requires an up-to-date branch: report it, or update the branch first when the update chore is on. Merge, pinned to the checked head:

```sh
gh pr merge <number> --squash --match-head-commit <head-sha>
```

Never add `--admin`. Do not pass `--delete-branch`. If the base uses a merge queue, the command queues the pull request instead of merging it; report that as queued. A pull request from a fork merges the same way.
