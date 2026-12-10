//! Pull requests on GitHub and Azure DevOps.
//!
//! - `open`, `sync`, `wait` and `host_command` are the `jidoka pr open`, `sync`, `wait` and `host` commands.
//! - `host` reads and writes pull requests; `workspace` holds the checks `open` and `sync` share.
//! - `state` is the pull request state a Run follows, which `run sync` and the dashboard read.

pub(crate) mod host;
pub(crate) mod host_command;
pub(crate) mod open;
pub(crate) mod state;
pub(crate) mod sync;
pub(crate) mod wait;
pub(crate) mod workspace;
