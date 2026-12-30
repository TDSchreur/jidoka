## Fixed

- `jidoka run begin` with a session warning now leaves the run blocked until you answer whether to continue it there or in a fresh session, instead of showing it as running. A caller that carries on must run `jidoka run resume <id> --source <text>` first (#889).
