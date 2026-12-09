# Azure DevOps commands

Commands for [jidoka-pr-watch](../SKILL.md) on Azure Repos, using the Azure CLI with the `azure-devops` extension, signed in as the user (`az login` or `AZURE_DEVOPS_EXT_PAT`).

## Windows and quoting

On Windows the Azure CLI is `az.cmd`. PowerShell finds it when you type `az`, but arguments pass through `cmd.exe`, which mangles inline JSON and quotes. So never pass a JSON body on the command line: write it to a file in a temporary directory outside the repository (`mktemp -d` on Linux, `$env:TEMP` on Windows) and pass it with `--in-file`. In PowerShell, write it as UTF-8 without a byte order mark, for example `[IO.File]::WriteAllText($path, $json)`, since `az` reads the file as UTF-8 by default. Delete the files afterwards.

## Where

Take the organization URL, project and repository from `git remote get-url origin`:

- `https://dev.azure.com/<org>/<project>/_git/<repo>` (an `https://<user>@dev.azure.com/...` prefix may be present)
- `git@ssh.dev.azure.com:v3/<org>/<project>/<repo>`
- `https://<org>.visualstudio.com/<project>/_git/<repo>`

The organization URL is `https://dev.azure.com/<org>`. Decode `%20` and other escapes in project and repository names. Pass `--org <org-url> --detect false` to every command so nothing depends on `az devops configure` defaults.

## Watched pull requests

```sh
az repos pr list --org <org-url> --detect false --project <project> --repository <repo> --creator me --status active --top 100 --output json
```

`--creator me` resolves to the signed-in identity. Drop entries with `isDraft: true`. Use `pullRequestId`, `sourceRefName` and `targetRefName` (strip `refs/heads/`), `lastMergeSourceCommit.commitId` as the head commit, `repository.id` as the repository id for the calls below, and `mergeStatus`: `conflicts` means a merge conflict; `queued` means Azure is still computing it, so check again next pass. `createdBy.id` is the user's identity id; use it to recognize the user's comments. The pull request's web URL is `https://dev.azure.com/<org>/<project>/_git/<repo>/pullrequest/<pullRequestId>`; the `url` field is an API address, not this one. A pull request with `forkSource` set comes from a fork: fetch and push with `forkSource.repository.remoteUrl` instead of `origin`.

## Threads

```sh
az devops invoke --org <org-url> --detect false --area git --resource pullRequestThreads --route-parameters project=<project> repositoryId=<repository-id> pullRequestId=<id> --api-version 7.1 --output json
```

The response's `value` lists the threads. Ignore threads with `isDeleted: true` and system threads (every comment has `commentType: "system"`, such as votes and pushes). Watch threads with `status` `active` or `pending`; any other status is already resolved. `threadContext.filePath` is the file a thread is about (drop its leading `/` in a Finding's location, and take the line from `threadContext.rightFileStart.line`); a thread without it is a general comment, and on Azure DevOps it can be resolved too. Compare `comments[].author.id` with the user's id. The comment with the highest `id` that is not deleted is the latest. A thread's link is the pull request's web URL followed by `?discussionId=<thread-id>`. That link is shared by every comment in the thread, so a comment's `--review-comment` link for a Finding is the pull request's web URL followed by `?discussionId=<thread-id>&commentId=<comment-id>`: it names the pull request, the thread and the comment, and still opens the thread.

Reply to a thread with `reply.json` holding `{"content": "<reply>", "parentCommentId": 1, "commentType": 1}` (`1` is the thread's first comment; `commentType` `1` is text):

```sh
az devops invoke --org <org-url> --detect false --area git --resource pullRequestThreadComments --route-parameters project=<project> repositoryId=<repository-id> pullRequestId=<id> threadId=<thread-id> --http-method POST --in-file reply.json --api-version 7.1 --output json
```

Resolve a fixed thread with `status.json` holding `{"status": "fixed"}`:

```sh
az devops invoke --org <org-url> --detect false --area git --resource pullRequestThreads --route-parameters project=<project> repositoryId=<repository-id> pullRequestId=<id> threadId=<thread-id> --http-method PATCH --in-file status.json --api-version 7.1 --output json
```

Leave a declined thread's status `active`.

## Ask for another look

Azure DevOps has no re-request. List the reviewers:

```sh
az repos pr reviewer list --org <org-url> --detect false --id <id> --output json
```

Each entry has `id`, `displayName` and `vote`: `-5` is "waiting for author", `-10` rejected, `0` no vote, `5` and `10` approved. Leave out groups (`isContainer: true`). Mention each reviewer whose vote is `-5`, and each author (`author.id`) of a thread you fixed, as `@<identity-id>` in the comment's markdown. Unlike the other placeholders here, the angle brackets are literal Azure DevOps syntax: the id goes inside them, as in `@<6f1c0a2e-...>`. Azure DevOps turns that into a mention and notifies them. Post one general thread with `thread.json`, for example:

```json
{"comments": [{"parentCommentId": 0, "content": "@<identity-id> @<identity-id> The review comments are addressed in <sha>. Could you take another look?", "commentType": 1}], "status": "closed"}
```

```sh
az devops invoke --org <org-url> --detect false --area git --resource pullRequestThreads --route-parameters project=<project> repositoryId=<repository-id> pullRequestId=<id> --http-method POST --in-file thread.json --api-version 7.1 --output json
```

Status `closed` keeps this note from counting as an unresolved thread; the mention still notifies.

## Failing policy builds

In `az repos pr policy list` (see "Merge"), a build policy has `context.buildId`; with `status` `rejected` its build failed. Other rejected policies (a required reviewer, a linked work item) are not CI. Read the build and the failed task's log:

```sh
az pipelines runs show --org <org-url> --detect false --project <project> --id <build-id> --output json
az devops invoke --org <org-url> --detect false --area build --resource timeline --route-parameters project=<project> buildId=<build-id> --api-version 7.1 --output json
az devops invoke --org <org-url> --detect false --area build --resource logs --route-parameters project=<project> buildId=<build-id> logId=<log-id> --accept-media-type text/plain --out-file <temp-dir>/task.log --api-version 7.1
```

A policy whose `context.isExpired` or `context.buildIsNotCurrent` is true ran on an older head: wait for the new build. In the timeline, `records` with `type` `Task` and `result` `failed` are the failed steps, and their `log.id` is the `<log-id>`. The log is plain text, written to `task.log`; read it, then delete it. When the timeline has no failed `Task` (the build never ran a step, for example because no agent was available), read the `issues` of its failed records and the build's `validationResults` from `az pipelines runs show` instead, and treat the failure as infrastructure.

The base branch's latest result for the same pipeline (`definition.id` in the build):

```sh
az pipelines runs list --org <org-url> --detect false --project <project> --pipeline-ids <definition-id> --branch refs/heads/<base> --status completed --query-order QueueTimeDesc --top 1 --output json
```

A `result` of `failed` means it fails on the base too; no run, or any other result, means you cannot tell, so it does not count as failing there.

## Update a behind branch

Azure DevOps has no update-branch call, so use the local merge in "Update behind branches". Push with `git push origin HEAD:<branch>` (to `forkSource.repository.remoteUrl` for a fork).

## Merge

Merge-ready needs `mergeStatus` `succeeded` (from the list above) and every blocking policy passed:

```sh
az repos pr policy list --org <org-url> --detect false --id <id> --output json
```

Each entry's `status` must be `approved` or `notApplicable` wherever `configuration.isBlocking` is true; `queued`, `running`, `rejected` and `broken` are not ready. A non-blocking policy that is `rejected` or `broken` still holds the merge, as a failing check does on GitHub; `queued` and `running` non-blocking ones do not. Complete the pull request with `complete.json`, pinned to the checked head, holding:

```json
{"status": "completed", "lastMergeSourceCommit": {"commitId": "<head-sha>"}, "completionOptions": {"mergeStrategy": "squash", "deleteSourceBranch": false, "bypassPolicy": false}}
```

```sh
az devops invoke --org <org-url> --detect false --area git --resource pullRequests --route-parameters project=<project> repositoryId=<repository-id> pullRequestId=<id> --http-method PATCH --in-file complete.json --api-version 7.1 --output json
```

Never set `bypassPolicy`. Completion can finish asynchronously: read the pull request again and report `status` `completed` as merged; a `mergeFailureMessage` is the reason to report if it did not.
