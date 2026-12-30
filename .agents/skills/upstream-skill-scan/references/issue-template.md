# Issue template

Title: what changes for Jidoka, not that upstream changed. "Review uncommitted files in jidoka-code-review", not "Sync code-review with upstream".

Write for a reader who has not seen the comparison. Leave out a section that has nothing to say, except Acceptance criteria.

```markdown
## Problem
What our skill does today, with the passage quoted, and what goes wrong for the user. Say whether jidoka runs are affected or only direct use of the skill.

## What upstream did
The new text or behavior, quoted where the wording matters, with a link to the file at the scanned commit, and the reason upstream gave.

## What to build
Numbered changes per file, with a link to our file. Name every other place that needs the same change. Where we should differ from upstream, say how and why.

## Acceptance criteria
- [ ] <behavior a forward test can show, including a case that must stay the same>
- [ ] `skills/README.md` lists <skill> under upstream commit `<short sha>`, and names what we left out on purpose (only for skills with a pin)
- [ ] `changelog.d` fragment for a bundled skill
- [ ] Forward-tested by a fresh agent, with a `Skill check:` line in the commit
- [ ] The bundled text names none of this repository's scripts, branches or tools
- [ ] `scripts/verify.sh` passes

## Compatibility
Only when users have to act or an output format changes.

## Decision needed
Only on `needs-triage` issues: the question, the options and the recommendation.

## Not taken over
Upstream changes to the same skill that we leave out, with the reason.

---
Found by the `upstream-skill-scan` skill.
```

- Link with full commit hashes: `https://github.com/mattpocock/skills/blob/<sha>/skills/...` and `https://github.com/TDSchreur/jidoka/blob/<sha>/...`. Use the scanned commit for upstream and the current `origin/develop` for ours. Links to a branch change under the reader.
- Upstream changelogs mention issues as `#123` and thank people by `@name`. Leave both out: in our repository `#123` links to an unrelated issue, and `@name` notifies a stranger.
- Propose a pin only when the issue settles every upstream change to that skill up to that commit, whether taken over or left out.
- The repository is public: use no private paths, account names or run content.
