# Migrate an older layout

Run this before writing, when exploration found an older layout that committed its output. Present the changes, get a yes, then:

1. Copy each `docs/agents/*.md` to `.jidoka/agents/` with a plain file copy or `mv` (keep the content; it is the user's), then remove the old paths from the repo with `git rm`. Never use `git mv`: it stages the new path, and git tracks it even when an ignore rule matches. Remove `docs/agents/` when it is empty. Keep a file that is not Jidoka's own where it is and say so.
2. Move a root `jidoka.toml` to `.jidoka/jidoka.toml` the same way (copy, then `git rm` the old path), merging with any `[verify]` changes agreed in Section D of `SKILL.md`.
3. Remove the `## Agent skills` section from `AGENTS.md` or `CLAUDE.md`: from its heading, with every sub-section it has, up to the next `## ` heading or the end of the file. Leave everything else in the file alone.
4. Offer to remove the `.jidoka/` and `.scratch/` lines that earlier runs added to `.gitignore`. `jidoka run begin` adds both to `.git/info/exclude` the next time a run starts, so do not add `.scratch/` yourself; `SKILL.md` Section D already covers `.jidoka/`.
5. Check that `git ls-files .jidoka` prints nothing; if it lists a file, run `git rm --cached` on it. Leave these removals staged or modified but **uncommitted**, and tell the user to commit them on a branch of their choosing: other clones keep the old files until then, and the base branch is not this skill's to change.

Nothing in Jidoka reads the old paths any more, so re-running this skill is the whole migration.
