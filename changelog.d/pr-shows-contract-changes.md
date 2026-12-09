## Changed

- Pull requests that Jidoka writes list each approved breaking change under Merge Danger as a one-way door, with what callers must do, or say in one line that the compatibility review found no public contract change. The review record in the description names the compatibility review's reviewed commit and outcome.
- `jidoka-pr-review` runs `jidoka-compat-review` on a colleague's pull request when it is installed, and drafts each verified break that the pull request does not announce as a must-fix comment.
