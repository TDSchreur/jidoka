## Fixed

- `jidoka doctor`'s `windows-lint` check now looks at the toolchain the project folder selects (such as one pinned in `rust-toolchain.toml`), not the home folder's default. When that toolchain is not installed the check is skipped, and doctor does not install it.
