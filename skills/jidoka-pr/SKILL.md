---
name: jidoka-pr
description: "Write a pull request description that reviewers can scan quickly: a visual summary (diagram, diff-sketch or tree), before-and-after evidence, and merge danger (one-way or two-way door, blast radius). Use whenever drafting, rewriting or refreshing a pull request or merge request description, also after new commits on an open pull request."
metadata:
  credits:
    skill: show-me
    author: Dex Horthy
    organisation: Humanlayer
    url: "https://github.com/humanlayer/skills/blob/main/plugins/show-me/skills/show-me/SKILL.md"
---

Before drafting, look for the repository's own pull request template on the base branch. Run `git fetch origin <base>`, then read it from the remote, not the working tree, since the local branch may be behind: `.github/pull_request_template.md`, `.github/PULL_REQUEST_TEMPLATE/`, `docs/pull_request_template.md` or `pull_request_template.md` (Azure Repos: `.azuredevops/pull_request_template.md`; Forgejo: also `.forgejo/pull_request_template.md` or `.gitea/pull_request_template.md`). Use `git show origin/<base>:<path>` or `git ls-tree` to read it.

When the repository has a template, fill it in: keep its headings, order and checklist, and replace placeholders with real content. Add the visual, evidence, merge danger and review content below only where the template has no place for it, as extra sections at the end. Otherwise draft the PR body from the built-in template below. Return only the final description.

When the pull request already exists, run `jidoka pr host --json` first: on `provider` `forgejo` follow "Forgejo"; otherwise refresh its description instead of starting over (see "Refresh").

Built-in template for the PR body:

```markdown
## Summary

<optional: linked tickets or spec>

<optional: **Decision:** the ADR this change adds or follows>

<diagram, diff-sketch, or tree>

## Evidence

- **Before:** <screenshot/output/failing test run>
  **After:** <screenshot/output/passing test run>
- **Skill check:** <what was run and its outcome; only when the change edits agent skills>

## Merge Danger

**Door:** <one-way or two-way>

<optional: description>

<optional: approved breaking changes, or "No public contract changed.">

**Blast Radius:** <one-word description>

<optional: potential ramifications of merge>

## Review

<optional: the reviews that ran and their outcome, skipped reviews with the reason, and remaining findings>
```

## Refresh

Read the current description from the host, not from memory, since people edit it: `gh pr view <number> --json body` on GitHub, or the `description` field of `az repos pr show --id <id> --org <org-url> --detect false --output json` on Azure DevOps.

- Keep what a person wrote: notes, reviewer instructions, screenshots, ticked checklist boxes, and their edits inside generated sections. When you cannot tell who wrote a part, keep it.
- Keep the template's sections, headings and order.
- Rewrite only what the new commits changed: the Summary visual when the change's shape changed, and Evidence, Merge Danger and Review.
- Evidence describes the change as it is now: keep the before-and-after pairs that still hold, replace the ones the new commits made wrong, and add pairs for what they added.
- Review keeps the bullets of earlier rounds and adds one for each review that ran on the new commits.

Return the whole updated description.

## Forgejo

On a Forgejo host (`provider` `forgejo`), do not read the current description: there is no `gh` or `az` call to make, and Jidoka cannot read or refresh a Forgejo description. Write a fresh, whole description from the repository's template or the built-in one, also for a pull request that is already open. Tell the user that `jidoka pr open` does not refresh the description of an open Forgejo pull request, so they paste it on the pull request themselves if they want it there.

## Title

When you also write the title, make it imperative and under about 70 characters, and describe the change rather than the ticket.

## Sections

Skip all preambles and keep prose brief. Use the user's domain language from `GLOSSARY.md`. Leave out an optional part when it has nothing to say.

### Summary

When the change has tickets or a spec, put them on one line above the visual, in the form the tracker links or closes them by (a closing keyword such as `Closes #123`, or a plain link).

When the change adds an architecture decision record or follows one that constrains it, add a `**Decision:**` line with a link and a few words on what was decided. When the change makes a hard-to-reverse or surprising trade-off and no record exists, say so under Merge Danger so the reviewer can ask for one. Leave the line out when no decision is involved.

Pick the smallest view that makes the key point clear.

- Pseudocode: logic or an algorithm.
- Call tree: runtime control flow.
- Component tree: UI structure, including state and module boundaries that matter.
- Shallow file tree: file responsibility or a broad refactor.
- Mermaid: component interaction, control flow, or data flow.
- `diff`: what changes when the surrounding shape already exists; match the diff shape to the topic (component, file layout, call tree, state or control flow). For a file-layout change:

  ```diff
   src/
   ├── commands/
  +│   └── show-me.ts       # expands the slash command
   ├── sessions/
  -└── transport.ts
  +└── transport/
  +    ├── client.ts
  +    └── stream.ts
  ```

- Whole block: most of it is new, omitted context would hide ownership or order, or the user needs a copyable target shape.

Before drawing a visual, read [references/visuals.md](references/visuals.md), which has an example of each.

#### Guidance

Place each visual next to the short text it supports. Keep only the calls, files, props, states, and boundaries a reviewer needs to understand the change.

You may use one of these, you may use several, it is unlikely you will use all of them. Use your judgement and don't overwhelm the reviewer.

### Evidence

Concrete evidence that the change works. Show a before and after.

Screenshots are the best evidence - when the environment is set up for it and the change is visual.

Execution-based evidence is the next best. Test results, console output. Show the exact test that now fails and passes, using pseudocode.

When the change edits agent skills, include a `**Skill check:**` line taken from the commits' `Skill check:` lines. Leave it out otherwise.

### Merge Danger

Describe whether it's a one-way or two-way door. You can walk back through two-way doors, but not one-way doors. A PR that is cheap to roll back is lower risk. Changes that involve destructive actions or hard-to-reverse decisions are one-way doors.

Approved breaking changes make the door one-way, because callers move once the change ships. They are breaks of a public contract (a route, schema, CLI flag, config key, file format, event or exported API that callers outside the repository rely on) that the spec's Compatibility section names or a compatibility review reported.

List each break under the door, with what callers must do:

```markdown
- **Breaking:** `GET /orders` is renamed to `GET /purchase-orders`. Callers must switch to the new path; the old one returns 404.
```

When a compatibility review ran and found no public contract change, write the single line `No public contract changed.` instead.

Otherwise leave contracts out.

The blast radius is the potential impact or scope of the changes introduced by this PR. Consider all possibilities. Examples are layout shift, breakages for consumers, mobile responsiveness, etc.

### Review

This section is the pull request's record of the review done before it was opened, so a reader can see what was checked without the agent session. Include it when you were given review results, or when the work deliberately ran without a review. Leave it out when you know nothing about a review.

- One bullet per review that ran: its name, the commit or range it covered, and its outcome (no actionable findings, or how many findings were fixed and in how many rounds).
- One bullet per review that was skipped, with the reason.
- When the work finished with review findings still unresolved, for example because the user chose to finish with them listed, add a **Remaining findings:** list with one bullet per finding, its file and line, keeping the finding's wording.
