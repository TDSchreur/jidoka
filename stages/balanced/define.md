# Balanced: Define

When the request is clear and bounded, use it as the spec and state the plan and explicit acceptance criteria in the conversation; no tracker setup is needed for that. Otherwise follow Tracker setup in the shared procedures included below and use `jidoka-to-spec` once to write a concise spec from the request and the code, without interviewing the user, stating explicit acceptance criteria either way, as numbered lines that can each be tested on its own. When the request is the spec, the acceptance criteria include one compatibility line: "No public contract changes", or each breaking change the user approved, with what callers must do. When the request implies a break (it renames, removes or changes a route, flag, field, config key, format or other contract that callers outside the repository rely on) that the user has not explicitly approved, ask them before listing it. Before Build, if the plan and criteria exist only in the conversation, follow Saving the plan in the shared procedures included below.

Use `jidoka-to-tickets` only when the work has multiple pieces that benefit from separate tracking. Use `jidoka-grill-with-docs` only when an ambiguity blocks implementation, and limit it to that ambiguity. Reuse existing specs and tickets rather than recreating them. In a Define pass after a Rework, follow Back in Define after a Rework, below, instead of writing a spec. Reading or publishing specs and tickets in the tracker needs Tracker setup first.

When these artifacts are needed, store them in the tracker configured in `.jidoka/agents/issue-tracker.md` in the main checkout.

Follow Define rules in the shared procedures included below for the whole Define stage.
