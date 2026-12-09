## Fixed

- A run that blocks and resumes more than 1000 times now keeps its newest events and drops the oldest, instead of ignoring new ones, so the last event in `jidoka run inspect` matches the run's status (#744). Inspect notes when older events were dropped.
