---
status: accepted
---

# Contract changes are not routed to Fast

The `jidoka` skill used to send mechanical renames and deletions to `jidoka-fast`, which has no Check stage, so a renamed route or removed flag never met the compatibility review ([ADR-0049](0049-the-compatibility-review-always-runs-in-balanced-and-full.md)). The skill now picks Balanced for a change expected to remove, rename or change a public contract, or Full when the new contract or how callers move to it still needs design, even when the edit itself is mechanical. Renames and deletions of internal code stay Fast. An explicit request for Fast still wins, so a Fast Build ends with its own compatibility self-check of the diff, and an unapproved break stops the run for the user's decision instead of reaching Finish.

## Consequences

- Some small, mechanical contract renames now cost a Balanced run with Check.
- The routing depends on the agent recognising a public contract; the Fast self-check is the backstop when it does not.
