## Fixed

- The `jidoka-pr-watch` skill failed to load in Copilot CLI on Windows because its `description` contained an unquoted colon, which is not valid YAML. The colon is gone. A new test now parses the frontmatter of every skill and reviewer agent as YAML, so such a description fails the build instead of reaching users.
