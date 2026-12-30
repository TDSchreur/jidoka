## Fixed

- `jidoka run stats` and `jidoka run check` no longer tie the session that runs them to the run, so analyzing an unfinished run does not add the analyst's token usage to it or make its agent look active (#890).
