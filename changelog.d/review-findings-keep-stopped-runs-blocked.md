## Fixed

- Recording only `review` Findings on a run, as `jidoka-pr-watch` does with review comments, no longer counts as agent activity, so a run whose agent stopped stays blocked with "Agent stopped; it may need you" instead of showing running with nobody working on it.
