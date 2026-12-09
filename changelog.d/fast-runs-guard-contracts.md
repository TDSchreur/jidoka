## Changed

- The `jidoka` skill no longer picks `jidoka-fast` for a change expected to remove, rename or change a public contract, such as an HTTP route, a CLI flag or a configuration key; it picks `jidoka-balanced`, or `jidoka-full` when the new contract or how callers move to it still needs design. Renames and deletions of internal code can still be Fast, and an explicit request for Fast still wins.
- A `jidoka-fast` Build now ends with a compatibility self-check of the diff against the plan's compatibility line, using `jidoka-compat-review` when it is installed. An unapproved break is restored, or the run stops and asks you before Finish.
