---
status: accepted
---

# Fact-finding is routed in every mode

Define used to stay wholly on the coordinator in `jidoka-fast` runs and small changes ([ADR-0018](0018-finish-is-routed-in-every-mode-and-starters-offer-complex-models.md)), and the Stage summary said "model routing not applied", which read like a skipped requirement. Only the interview has to stay with the coordinator, and those runs have no spec or tickets to hand off, but their code and docs lookups are cheap work for the Define model. Fact-finding is now routed in every mode, and a run with no lookups says "Define stayed on the session model: no lookups to route".

## Considered Options

- **Keep Define unrouted for Fast and small runs, only reword the line.** Rejected: it left the lookups on the most expensive model.
- **Route the interview too.** Rejected: it is a conversation with the user and runs in the user's session.

## Consequences

- A Fast or small run that needs a lookup starts a fresh agent for it; a hand-off for a single lookup can cost more than it saves, so the coordinator may still do a trivial one itself.
