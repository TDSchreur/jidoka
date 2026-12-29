## Added

- `jidoka run update --spec` and `jidoka group create --spec` accept a link to one comment: `<issue URL>#issuecomment-<number>` (GitHub, GitHub Enterprise, Forgejo) or `<work item URL>#<number>` (Azure Boards). Other query strings and fragments are still refused because they can carry secrets (#864).
