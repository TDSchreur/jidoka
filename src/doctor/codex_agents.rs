//! The Codex `overrides` check of `jidoka doctor`: custom agents that can replace the routed model or effort.
//! A custom agent named like a built-in one replaces it, and its own `model` and `model_reasoning_effort`
//! take precedence over the values passed to a spawn. Agents with other names are started only when asked
//! for by name, so they are not reported.

use super::{Check, Machine, read_doc};
use crate::agent::Agent;
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

/// The agents built into Codex; a spawn without an agent type uses `default`.
const BUILT_IN_AGENTS: [&str; 3] = ["default", "worker", "explorer"];
/// The keys of an agent file that take precedence over the values passed to a spawn.
const ROUTED_KEYS: [&str; 2] = ["model", "model_reasoning_effort"];

/// Reads the custom agents of the Codex home and the project's Codex folders, without working out which wins.
///
/// The project's folders are `.codex` in every folder from `root` down to `start`.
pub(super) fn overrides_check(root: &Path, start: &Path, machine: &Machine) -> Check {
    let mut folders = vec![Agent::Codex.home(&machine.home, machine.var)];
    folders.extend(
        project_folders(root, start)
            .iter()
            .map(|folder| folder.join(".codex")),
    );
    // The Codex home can be one of the project's folders; it is read once.
    let mut seen = HashSet::new();
    folders.retain(|folder| seen.insert(canonical(folder)));
    let mut scan = Scan::default();
    // Declared files first, so that the search of the `agents` folders can leave them out, as Codex does.
    for folder in &folders {
        scan.declared_agents(folder, &machine.home);
    }
    for folder in &folders {
        scan.agents_folder(&folder.join("agents"));
    }
    scan.check()
}

/// The folders from `root` down to `start`, written as `root` is, so messages keep the readable path.
///
/// Only `root` and `start` are returned when `start` is not below `root`.
fn project_folders(root: &Path, start: &Path) -> Vec<PathBuf> {
    // Git can print the root in another form than the current folder, so both are resolved to compare them.
    let resolved_start = canonical(start);
    let Ok(below) = resolved_start.strip_prefix(canonical(root)) else {
        return vec![root.to_path_buf(), start.to_path_buf()];
    };
    let mut folder = root.to_path_buf();
    let mut folders = vec![folder.clone()];
    for part in below.components() {
        folder.push(part);
        folders.push(folder.clone());
    }
    folders
}

#[derive(Default)]
struct Scan {
    found: Vec<String>,
    unreadable: Vec<String>,
    /// Canonical paths of the files a `config.toml` names with `config_file`.
    declared: HashSet<PathBuf>,
    /// Canonical path and agent name of each agent already looked at, so none is reported twice.
    agents: HashSet<(PathBuf, String)>,
    /// Canonical paths of the folders already searched, which stops symbolic link loops.
    folders: HashSet<PathBuf>,
}

impl Scan {
    /// The `[agents.<name>] config_file` entries of `config.toml` in `folder`.
    fn declared_agents(&mut self, folder: &Path, user_home: &Path) {
        let path = folder.join("config.toml");
        let config = match read_table(&path) {
            Ok(config) => config,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(_) => return self.cannot_read(&path),
        };
        let Some(agents) = config.get("agents").and_then(toml::Value::as_table) else {
            return;
        };
        for (name, agent) in agents {
            // `[agents]` also holds plain settings, and an agent without `config_file` has no file to read.
            let Some(file) = agent.get("config_file").and_then(toml::Value::as_str) else {
                continue;
            };
            // A relative path is relative to the folder of `config.toml`; a leading `~` is the user's home.
            let file = match Path::new(file).strip_prefix("~") {
                Ok(rest) => user_home.join(rest),
                Err(_) => folder.join(file),
            };
            self.declared.insert(canonical(&file));
            self.agent_file(&file, Some(name));
        }
    }

    /// Every `*.toml` file in `folder` and its subfolders, following symbolic links.
    fn agents_folder(&mut self, folder: &Path) {
        if !self.folders.insert(canonical(folder)) {
            return;
        }
        let entries = fs::read_dir(folder).and_then(|entries| {
            entries
                .map(|entry| Ok(entry?.path()))
                .collect::<io::Result<Vec<_>>>()
        });
        let mut paths = match entries {
            Ok(paths) => paths,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(_) => return self.cannot_read(folder),
        };
        paths.sort();
        for path in paths {
            if path.is_dir() {
                self.agents_folder(&path);
            } else if path
                .extension()
                .is_some_and(|extension| extension == "toml")
                && !self.declared.contains(&canonical(&path))
            {
                self.agent_file(&path, None);
            }
        }
    }

    /// One agent file. Its `name` decides the agent; `declared_name` stands in when it has none.
    fn agent_file(&mut self, path: &Path, declared_name: Option<&str>) {
        let Ok(agent) = read_table(path) else {
            return self.cannot_read(path);
        };
        let own_name = agent
            .get("name")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty());
        // Codex ignores a file found in an `agents` folder that has no name.
        let Some(name) = own_name.or(declared_name) else {
            return;
        };
        if !BUILT_IN_AGENTS.contains(&name)
            || !self.agents.insert((canonical(path), name.to_string()))
        {
            return;
        }
        for key in ROUTED_KEYS {
            if let Some(value) = agent
                .get(key)
                .and_then(toml::Value::as_str)
                .filter(|value| !value.is_empty())
            {
                self.found.push(format!(
                    "agent {name} sets {key}={value} in {}",
                    path.display()
                ));
            }
        }
    }

    fn cannot_read(&mut self, path: &Path) {
        self.unreadable.push(path.display().to_string());
    }

    fn check(mut self) -> Check {
        if !self.found.is_empty() {
            self.found.sort();
            return Check::warning(
                "overrides",
                format!(
                    "{}; a custom agent with the name of a built-in one can replace the model or effort the policy routes",
                    self.found.join("; ")
                ),
                "Remove these keys from the agent files while you use model routing.",
            );
        }
        if !self.unreadable.is_empty() {
            self.unreadable.sort();
            self.unreadable.dedup();
            return Check::skipped(
                "overrides",
                format!(
                    "could not read {}, so custom agents there were not checked",
                    self.unreadable.join(", ")
                ),
            );
        }
        Check::pass(
            "overrides",
            "no Codex custom agent named default, worker or explorer sets a model or effort",
        )
    }
}

/// A TOML file, read with the same limits as other project files.
fn read_table(path: &Path) -> io::Result<toml::Table> {
    toml::from_str(&read_doc(path)?).map_err(io::Error::other)
}

/// The path without symbolic links, or as given when it cannot be resolved.
fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
