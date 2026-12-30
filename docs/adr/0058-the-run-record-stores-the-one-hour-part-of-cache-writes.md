---
status: accepted
---

# The run record stores the one-hour part of cache writes

Anthropic charges a cache write with a one-hour lifetime more than a five-minute one, and cost is computed at read time from stored counts. The run record therefore gets one optional count per token count, `cache_write_1h`: the part of `cache_write` with a one-hour lifetime. It is an "of which" count, like `reasoning`, so `cache_write` and fresh tokens keep their meaning. An absent value means the log reported no one-hour writes, and all of `cache_write` is priced at the five-minute rate.

A usage row per lifetime was rejected: it would split rows everywhere for one price detail.

## Consequences

Stored usage without the field keeps the five-minute estimate until it is collected again, and for good when its log is gone.
