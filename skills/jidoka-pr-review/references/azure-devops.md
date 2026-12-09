# Azure DevOps commands

Commands for [jidoka-pr-review](../SKILL.md) on Azure Repos, using the Azure CLI with the `azure-devops` extension, signed in as the user (`az login` or `AZURE_DEVOPS_EXT_PAT`).

On Windows the Azure CLI is `az.cmd`, and its arguments pass through `cmd.exe`, which mangles inline JSON and quotes. Never pass a JSON body on the command line: write it to a file in a temporary directory outside the repository (`mktemp -d` on Linux, `$env:TEMP` on Windows; in PowerShell write UTF-8 without a byte order mark, `[IO.File]::WriteAllText($path, $json)`) and pass `--in-file`.

## Where

Take organization, project and repository from `git remote get-url origin`:

- `https://dev.azure.com/<org>/<project>/_git/<repo>` (an `https://<user>@` prefix may be present)
- `git@ssh.dev.azure.com:v3/<org>/<project>/<repo>`
- `https://<org>.visualstudio.com/<project>/_git/<repo>`

The organization URL is `https://dev.azure.com/<org>`. Decode `%20` and other escapes. Pass `--org <org-url> --detect false` to every command.

Signed-in user: `az account show --query user.name -o tsv` (compare case-insensitively with `createdBy.uniqueName`).

## List pull requests

```sh
az repos pr list --org <org-url> --detect false --project <project> --repository <repo> --status active --top 100 --output json
az repos pr list --org <org-url> --detect false --project <project> --repository <repo> --status active --reviewer me --top 100 --output json
```

Drop `isDraft: true` and the user's own. The second list marks the ones the user is a reviewer on. Use `pullRequestId`, `title`, `createdBy.displayName`, `creationDate`, `sourceRefName` and `targetRefName` (strip `refs/heads/`), `lastMergeSourceCommit.commitId` (head) and `repository.id`. The web URL is `https://dev.azure.com/<org>/<project>/_git/<repo>/pullrequest/<pullRequestId>`.

## Read one

```sh
az repos pr show --org <org-url> --detect false --id <id> --output json
az repos pr work-item list --org <org-url> --detect false --id <id> --output json
az repos pr policy list --org <org-url> --detect false --id <id> --output json
az devops invoke --org <org-url> --detect false --area git --resource pullRequestThreads --route-parameters project=<project> repositoryId=<repository-id> pullRequestId=<id> --api-version 7.1 --output json
git fetch origin <target> <source>
git diff --stat origin/<target>...origin/<source>
git diff origin/<target>...origin/<source> -- <path>
```

The description is `description`; `status` is `active`, `completed` (merged) or `abandoned`. Work item details: `az boards work-item show --org <org-url> --detect false --id <wi> --output json`. In threads, ignore `isDeleted: true` and system threads (every comment `commentType: "system"`). For a pull request from a fork (`forkSource` set), fetch from `forkSource.repository.remoteUrl` instead, or fetch `refs/pull/<id>/merge` from origin and diff its two parents.

## Earlier review

```sh
az devops invoke --org <org-url> --detect false --area git --resource pullRequestIterations --route-parameters project=<project> repositoryId=<repository-id> pullRequestId=<id> --api-version 7.1 --output json
```

In the threads (see "Read one"), the user's comments are those whose `author.uniqueName` matches the signed-in user, case-insensitively. None means a first review. Otherwise take the newest `publishedDate` among them. Each iteration in the response's `value` is one push to the pull request, with `id`, `createdDate` and `sourceRefCommit.commitId`: the newest iteration created before that comment is the one the user saw, and its `sourceRefCommit.commitId` is the last reviewed commit.

The user's earlier threads are those whose first comment (`id` 1) is the user's and whose `status` is `active` or `pending`. Reply to one with `reply.json` holding `{"content": "<reply>", "parentCommentId": 1, "commentType": 1}`:

```sh
az devops invoke --org <org-url> --detect false --area git --resource pullRequestThreadComments --route-parameters project=<project> repositoryId=<repository-id> pullRequestId=<id> threadId=<thread-id> --http-method POST --in-file reply.json --api-version 7.1 --output json
```

Resolve an addressed thread with `status.json` holding `{"status": "fixed"}`:

```sh
az devops invoke --org <org-url> --detect false --area git --resource pullRequestThreads --route-parameters project=<project> repositoryId=<repository-id> pullRequestId=<id> threadId=<thread-id> --http-method PATCH --in-file status.json --api-version 7.1 --output json
```

## Post the comments

One thread per comment. For an inline comment, `thread.json`:

```json
{
  "comments": [{"parentCommentId": 0, "content": "<comment>", "commentType": 1}],
  "status": "active",
  "threadContext": {
    "filePath": "/src/app.ts",
    "rightFileStart": {"line": 42, "offset": 1},
    "rightFileEnd": {"line": 42, "offset": 1}
  }
}
```

`filePath` starts with `/` and must be one of the pull request's changed files (`git diff --name-only <merge-base> <head>`). For the summary, leave out `threadContext`.

```sh
az devops invoke --org <org-url> --detect false --area git --resource pullRequestThreads --route-parameters project=<project> repositoryId=<repository-id> pullRequestId=<id> --http-method POST --in-file thread.json --api-version 7.1 --output json
```

Do not vote (`az repos pr set-vote`) unless the user asks. Link to the posted comments with the pull request's web URL followed by `?discussionId=<thread-id>`.
