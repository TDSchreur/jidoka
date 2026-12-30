# Credits

Adapted from `retro` in [mattpocock/skills](https://github.com/mattpocock/skills/tree/558baad362af1352fb24c7998d758ba15ed8d581/skills/engineering/retro), commit `558baad362af1352fb24c7998d758ba15ed8d581` (MIT; the license is installed with the skill).

What changed:

- It reads the record of a Jidoka run (Findings, Reworks, gates, CI outcomes, requests and blocks) as well as session logs, from Claude Code, Codex or Copilot.
- The `writing-for-agents` dependency is left out; the few style rules that matter are in `SKILL.md`.
- The claim that only the reviewer reads the coding standards is left out: build stages check them too.
- Changes to the user's global instruction files are left out, and so is a finding for a missing check that no moment in the session shows.
- Every candidate must name its moment, and a cheap one-off is not a candidate.
- The user can take a candidate further as a Jidoka run or an issue in the project's tracker.
