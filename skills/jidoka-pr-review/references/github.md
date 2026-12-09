# GitHub commands

Commands for [jidoka-pr-review](../SKILL.md) on GitHub, using the `gh` CLI signed in as the user. They work the same in Bash and PowerShell.

## Who and where

- Signed-in user: `gh api user --jq .login`
- Repository: `gh repo view --json owner,name`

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

`gh pr view` fails with "Could not resolve to a PullRequest" when the number is an issue; `gh issue view <n> --json title,state,closedByPullRequestsReferences` then shows it and the pull requests that closed it. Linked issues: `gh issue view <n> --json title,body`. Existing inline review comments: `gh api repos/<owner>/<name>/pulls/<number>/comments --paginate`.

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
gh api repos/<owner>/<name>/pulls/<number>/reviews --method POST --input review.json
```

`line` is the line number in the new file and must be inside a diff hunk; otherwise GitHub rejects the whole review with 422 "Line could not be resolved". Then move that comment into `body` and post again. A code suggestion is a fenced block with the language `suggestion` holding the replacement lines. The response's `html_url` is the review link.
