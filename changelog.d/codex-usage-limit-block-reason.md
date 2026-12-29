## Fixed

- A Codex run stopped by the usage limit is now blocked with "Usage limit reached" instead of "Agent stopped; it may need you". A rate-limit window at 100% alone is no longer a pause, and older Codex versions that do not log the limit error show no usage-limit pause (#808).
