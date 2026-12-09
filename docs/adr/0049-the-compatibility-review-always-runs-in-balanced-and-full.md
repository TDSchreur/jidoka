---
status: accepted
---

# The compatibility review always runs in Balanced and Full

Check gained a second Review, `compatibility`, which runs [`jidoka-compat-review`](../../skills/jidoka-compat-review/SKILL.md) on the range since the base commit. Like `code-review`, it is on the Balanced and Full floor with no path triggers, and leaving Check needs `checks-recorded --check compatibility`. Public contracts live in arbitrary files (routes in constants, config keys, flags, serialized types), so no path glob can tell when the review is needed; the price is one more review agent per Check.

An unapproved break is never dismissed or deferred on the agent's own judgment. Its Rework either restores the contract in Build (for example by keeping the old name working) or, when the user wants the break, goes to Define with the user's `--decision`, which records the break as an approved break in the spec's Compatibility section. Approved breaks are not Findings.

## Considered Options

- **Path triggers, as for the security review.** Rejected: a contract can sit in any file, so a glob misses breaks silently.
- **Let the agent dismiss or defer a break it thinks is harmless.** Rejected: whether callers may break is the user's decision, not a review judgment.
- **Fold it into `jidoka-code-review`.** Rejected: a separate check names the break in the gate and the dashboard, and keeps the code review focused.

## Consequences

- Every Balanced and Full Check costs one more review agent.
- A run already in Check when Jidoka is upgraded must also record `compatibility` before it can advance. Runs past Check are unaffected.
- A break the user wants costs a Rework through Define, which counts toward the three Reworks.
