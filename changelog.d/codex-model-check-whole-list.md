## Fixed

- `jidoka doctor`'s `model` check for Codex now judges each Stage's ordered list as a whole. A list with some models missing from the catalog and at least one listed passes and names the missing ones; only a list with no listed model warns (#836).
