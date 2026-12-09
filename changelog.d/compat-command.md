## Added

- `.jidoka/jidoka.toml` can name a contract-diff command in an optional `[compat]` table, such as `["oasdiff", "breaking", "--fail-on", "ERR", "{base}:openapi.yaml", "openapi.yaml"]` or `["cargo", "semver-checks", "--baseline-rev", "{base}"]`. `{base}` and the `JIDOKA_BASE_COMMIT` variable carry the run's base commit; exit 0 means no break.
- `jidoka run compat <id>` runs that command in the run's worktree, prints the end of its log, records the outcome as a run report and exits non-zero when the tool reports a break or fails. Without a `[compat]` table it says so and exits 0. The compatibility review in Check runs it first and records each unapproved break it reports as a Finding.
- `jidoka doctor` shows the `[compat]` table as the `compat-command` check, and `/jidoka-setup` offers one when the project has an OpenAPI file, a Rust library crate or protobuf with buf, without installing any tool unless you agree.
