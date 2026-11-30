## Fixed

- Copilot usage records from newer Copilot CLI versions, which carry the API call ID only as `accounting.usageId`, are matched to their messages again, so their requests are categorized, their tool output is measured and subagent commands no longer claim a run.
