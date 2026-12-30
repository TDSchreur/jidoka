---
status: accepted
---

# Copilot usage limits come from session errors

Copilot logs a turn stopped by a limit as a `session.error` with `errorType` `quota` or `rate_limit`. Jidoka records the usage-limit pause from that type alone, replacing "Copilot usage limits are not detected" in [ADR-0035](0035-usage-tracking-reads-only-what-each-agent-logs.md). It never keeps the error's message.

## Consequences

`quota` has been seen in a Copilot CLI 1.0.117 log. `rate_limit` is documented but has not been seen in a log. Matching on `statusCode` 402 or on the message text was rejected: `errorType` is the documented category.
