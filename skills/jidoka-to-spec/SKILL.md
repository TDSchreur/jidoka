---
name: jidoka-to-spec
description: "Turn the current conversation into a spec and publish it to the project issue tracker: no interview, just synthesis of what you've already discussed."
disable-model-invocation: true
---

This skill takes the current conversation context and codebase understanding and produces a spec. Do not interview the user; the conversation and codebase already hold the answers, so just synthesize what you already know.

The issue tracker and triage label vocabulary are described in `.jidoka/agents/issue-tracker.md` and `.jidoka/agents/triage-labels.md` in the project's main checkout (a run's worktree has a copy). If they are missing, tell the user to run `/jidoka-setup`.

## Process

1. Explore the repo to understand the current state of the codebase, if you haven't already. Use the project's domain glossary vocabulary throughout the spec, and respect any ADRs in the area you're touching.

2. Sketch out the seams at which you're going to test the feature. Existing seams should be preferred to new ones. Use the highest seam possible. If new seams are needed, propose them at the highest point you can. The fewer seams across the codebase, the better - the ideal number is one.

Check with the user that these seams match their expectations, unless the calling workflow waives it; then choose them yourself and state them.

3. Write the spec using the template below, then publish it to the project issue tracker. Apply the `ready-for-agent` triage label - no need for additional triage.

<spec-template>

## Problem Statement

The problem that the user is facing, from the user's perspective.

## Solution

The solution to the problem, from the user's perspective.

## User Stories

A numbered list of user stories covering the primary actors, secondary actors and the edge cases that change behavior. Each user story should be in the format of:

1. As an <actor>, I want a <feature>, so that <benefit>

<user-story-example>
1. As a mobile bank customer, I want to see balance on my accounts, so that I can make better informed decisions about my spending
</user-story-example>

Leave out stories that only restate another one.

## Implementation Decisions

A list of implementation decisions that were made. This can include:

- The modules that will be built/modified
- The interfaces of those modules that will be modified
- Technical clarifications from the developer
- Architectural decisions
- Schema changes
- API contracts
- Specific interactions

Do not include specific file paths or code snippets, because they go out of date quickly.

Exception: if a prototype produced a snippet that encodes a decision more precisely than prose can (state machine, reducer, schema, type shape), inline it within the relevant decision and note briefly that it came from a prototype. Trim to the decision-rich parts, not a working demo, just the important bits.

## Compatibility

Always include this section. List the public contracts this change adds, changes or removes, by kind and name, for example "HTTP route GET /orders/{id}", "CLI flag --force" or "config key timeout". A public contract is anything outside the repository relies on: routes, schemas, CLI commands, flags, output and exit codes, config keys, environment variables, file formats, events and exported APIs.

If no public contract is touched, write "No public contracts touched." and "Breaking changes: none".

End with one of:

- `Breaking changes: none` (the default): every existing caller keeps working, so a renamed contract keeps its old name working too
- one bullet per approved break: what changes, why, and what callers must do

Write an approved break only when the user explicitly agreed to that break in the conversation or the spec; asking for a rename is not agreeing to drop the old name. If the change seems to need a break nobody approved, write "Breaking changes: none" and name the conflict as an open question in Further Notes.

## Testing Decisions

A list of testing decisions that were made. Include:

- A description of what makes a good test (only test external behavior, not implementation details)
- Which modules will be tested
- Prior art for the tests (i.e. similar types of tests in the codebase)

## Out of Scope

A description of the things that are out of scope for this spec.

## Further Notes

Any further notes about the feature.

</spec-template>
