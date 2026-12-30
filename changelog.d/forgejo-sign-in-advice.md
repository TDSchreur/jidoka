## Fixed

- `jidoka doctor` and the docs now name both Forgejo sign-in routes. `fj -H <host> auth login` only works for servers that `fj` has a client ID for (such as codeberg.org); for a self-hosted server the advice also says to create an access token under Settings → Applications and run `fj -H <host> auth add-key <username>`.
