//! The model-routing policy file: reading it, what it means for a run that starts, and the starter
//! `jidoka doctor --create-model-routing` writes.
//!
//! The file has an `agents` object with an entry per agent (`claude`, `codex`, `copilot`), each with a `stages` map
//! from Stage to model and effort and an optional `enabled`.
//!
//! A run starts in one agent. The caller must say which (`--agent`), and the run records only that agent's
//! policy: another agent's policy is never used instead.

use super::{ModelChoice, ModelRouting};
use crate::{agent::Agent, run::Stage};
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fmt, fs,
    io::{self, Read, Write},
    marker::PhantomData,
    path::{Path, PathBuf},
};

/// The policy file is user-owned and could be anything: larger files are not read.
const MAX_POLICY_BYTES: u64 = 1 << 20;

/// The agents a policy can have an entry for, in the order the policy and its messages list them. This
/// differs on purpose from the install menu order of `Agent::ALL`: policy files and messages already use it.
pub(crate) const POLICY_ORDER: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Copilot];

/// The options of `jidoka run start <title>`: only `--agent <name>`, the agent the run starts in.
pub(crate) fn parse_start_options(options: &[&str]) -> Result<Option<Agent>, String> {
    match options {
        [] => Ok(None),
        ["--agent"] => Err(format!("--agent needs {}.", Agent::list())),
        ["--agent", name] => Agent::parse(name)
            .map(Some)
            .ok_or_else(|| format!("Unknown agent {name:?}; use {}.", Agent::list())),
        ["--agent", _, extra, ..] | [extra, ..] => Err(format!("Unexpected option {extra:?}.")),
    }
}

/// One agent's model per Stage, as written in the file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct AgentPolicy {
    /// A disabled entry is not checked and routes nothing.
    pub(crate) enabled: bool,
    pub(crate) stages: BTreeMap<Stage, ModelChoice>,
    pub(crate) complex: BTreeMap<Stage, ModelChoice>,
}

impl AgentPolicy {
    /// What a run records for this agent: the per-Stage models, with no overrides yet.
    pub(crate) fn selection(&self, agent: Agent) -> ModelRouting {
        ModelRouting {
            agent,
            stages: self.stages.clone(),
            overrides: BTreeMap::new(),
            prior_choices: BTreeMap::new(),
            complex: self.complex.clone(),
        }
    }
}

/// What a policy file says.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Policy {
    /// No file, or switched off at the top. Nothing in a switched-off file is checked.
    Off,
    /// The `agents` form. At least one entry is present.
    Multi {
        claude: Option<AgentPolicy>,
        codex: Option<AgentPolicy>,
        copilot: Option<AgentPolicy>,
    },
}

/// What a policy means for a new run: the selection to record, if any, and a notice for the user.
#[derive(Default, PartialEq, Eq, Debug)]
pub(crate) struct Resolution {
    pub(crate) selection: Option<ModelRouting>,
    pub(crate) notice: Option<String>,
}

impl Resolution {
    fn selection(selection: ModelRouting) -> Self {
        Self {
            selection: Some(selection),
            notice: None,
        }
    }

    /// The result for a run in `host`, from `Policy::coverage`. A switched-off entry says nothing.
    fn resolved(policy: &Policy, host: Agent) -> Self {
        match policy.coverage(host) {
            None | Some(Coverage::NotRouted(NotRouted::SwitchedOff)) => Self::default(),
            Some(Coverage::Routed(selection)) => Self::selection(selection),
            Some(Coverage::NotRouted(why)) => Self {
                selection: None,
                notice: Some(why.text(host)),
            },
        }
    }
}

/// Why a run in some agent is not routed by a policy.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NotRouted {
    /// The `agents` form has no entry for the agent.
    NoEntry,
    /// The agent's entry has `enabled: false`.
    SwitchedOff,
}

impl NotRouted {
    /// What to tell the user about a run in `host`.
    pub(crate) fn text(self, host: Agent) -> String {
        match self {
            Self::NoEntry => format!(
                "The model-routing policy has no entry for {0}, so this run is not routed: every stage uses the session's model. Add \"agents\".\"{0}\" to route it.",
                host.name()
            ),
            Self::SwitchedOff => format!(
                "The {} entry of the model-routing policy is switched off, so this run is not routed: every stage uses the session's model.",
                host.name()
            ),
        }
    }
}

/// What a policy does for a run in one agent.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Coverage {
    Routed(ModelRouting),
    NotRouted(NotRouted),
}

impl Policy {
    /// What the policy does for a run in `agent`: the one place that decides which agent's part applies and
    /// why none does, for `jidoka run start` and for `jidoka doctor` alike. `None` when the policy is off.
    pub(crate) fn coverage(&self, agent: Agent) -> Option<Coverage> {
        if matches!(self, Self::Off) {
            return None;
        }
        Some(match self.entry(agent) {
            None => Coverage::NotRouted(NotRouted::NoEntry),
            Some(entry) if !entry.enabled => Coverage::NotRouted(NotRouted::SwitchedOff),
            Some(entry) => Coverage::Routed(entry.selection(agent)),
        })
    }

    /// The policy for a run that starts in `host`. `None` means the caller did not say, which is only
    /// acceptable when no entry is switched on.
    pub(crate) fn resolve(&self, host: Option<Agent>) -> Result<Resolution, String> {
        let Some(host) = host else {
            let Self::Multi {
                claude,
                codex,
                copilot,
            } = self
            else {
                return Ok(Resolution::default());
            };
            if [claude, codex, copilot]
                .iter()
                .all(|e| e.as_ref().is_none_or(|e| !e.enabled))
            {
                return Ok(Resolution::default());
            }
            return Err(format!(
                "the policy configures several agents ({}), so `jidoka run start` must be told which agent the run is in: add `--agent claude`, `--agent codex` or `--agent copilot`",
                self.configured().join(", ")
            ));
        };
        Ok(Resolution::resolved(self, host))
    }

    /// The entry for `agent`.
    pub(crate) fn entry(&self, agent: Agent) -> Option<&AgentPolicy> {
        match (self, agent) {
            (Self::Multi { claude, .. }, Agent::Claude) => claude.as_ref(),
            (Self::Multi { codex, .. }, Agent::Codex) => codex.as_ref(),
            (Self::Multi { copilot, .. }, Agent::Copilot) => copilot.as_ref(),
            (Self::Off, _) => None,
        }
    }

    /// The agents that have an entry, in `POLICY_ORDER`.
    pub(crate) fn configured(&self) -> Vec<&'static str> {
        POLICY_ORDER
            .into_iter()
            .filter(|agent| self.entry(*agent).is_some())
            .map(Agent::name)
            .collect()
    }
}

fn enabled_by_default() -> bool {
    true
}

/// A map that refuses a key it has already seen, which `BTreeMap` would quietly overwrite.
struct Unique<K, V>(BTreeMap<K, V>);

impl<'de, K, V> Deserialize<'de> for Unique<K, V>
where
    K: Deserialize<'de> + Ord + fmt::Debug,
    V: Deserialize<'de>,
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visit<K, V>(PhantomData<(K, V)>);
        impl<'de, K, V> de::Visitor<'de> for Visit<K, V>
        where
            K: Deserialize<'de> + Ord + fmt::Debug,
            V: Deserialize<'de>,
        {
            type Value = Unique<K, V>;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = BTreeMap::new();
                while let Some((key, value)) = map.next_entry::<K, V>()? {
                    let shown = format!("{key:?}").to_lowercase();
                    if out.insert(key, value).is_some() {
                        return Err(de::Error::custom(format!("duplicate entry `{shown}`")));
                    }
                }
                Ok(Unique(out))
            }
        }
        deserializer.deserialize_map(Visit(PhantomData))
    }
}

/// A Stage's choice as written: `model` is a string with an optional `effort`, or an ordered array of
/// `{ "model", "effort" }` entries that carry their own efforts.
#[derive(Deserialize)]
#[serde(try_from = "RawChoice")]
struct Written(ModelChoice);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawChoice {
    model: Value,
    effort: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawListEntry {
    model: String,
    effort: Option<String>,
}

impl TryFrom<RawChoice> for Written {
    type Error = String;

    fn try_from(raw: RawChoice) -> Result<Self, String> {
        match raw.model {
            Value::String(model) => Ok(Self(ModelChoice {
                model,
                effort: raw.effort,
                fallbacks: Vec::new(),
            })),
            Value::Array(values) => {
                if raw.effort.is_some() {
                    return Err(
                        "`effort` cannot sit beside a `model` array: give each entry its own"
                            .into(),
                    );
                }
                let entries = values
                    .into_iter()
                    .enumerate()
                    .map(|(index, value)| {
                        let entry: RawListEntry = serde_json::from_value(value)
                            .map_err(|error| format!("model entry {}: {error}", index + 1))?;
                        Ok(ModelChoice {
                            model: entry.model,
                            effort: entry.effort,
                            fallbacks: Vec::new(),
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                ModelChoice::from_entries(entries)
                    .map(Self)
                    .map_err(|problem| format!("`model` array: {problem}"))
            }
            _ => Err("`model` must be a string or an array of { \"model\", \"effort\" }".into()),
        }
    }
}

/// One entry of `agents`, as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    #[serde(default = "enabled_by_default")]
    enabled: bool,
    stages: Unique<Stage, Written>,
    #[serde(default)]
    complex: Option<Unique<Stage, Written>>,
}

/// The `agents` object, as written. A repeated agent is a duplicate-field error.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Agents {
    claude: Option<Entry>,
    codex: Option<Entry>,
    copilot: Option<Entry>,
}

/// The policy file as the user writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    /// Read from the raw text first (see `read`); accepted here so the file may spell it out.
    #[serde(default = "enabled_by_default")]
    #[expect(
        dead_code,
        reason = "read from the raw text in `read`; the field only lets serde accept it"
    )]
    enabled: bool,
    agents: Agents,
}

fn unwrap_written(choices: BTreeMap<Stage, Written>) -> BTreeMap<Stage, ModelChoice> {
    choices
        .into_iter()
        .map(|(stage, Written(choice))| (stage, choice))
        .collect()
}

impl From<Entry> for AgentPolicy {
    fn from(entry: Entry) -> Self {
        Self {
            enabled: entry.enabled,
            stages: unwrap_written(entry.stages.0),
            complex: entry
                .complex
                .map_or_else(BTreeMap::new, |choices| unwrap_written(choices.0)),
        }
    }
}

impl Agents {
    fn into_policy(self) -> Result<Policy, String> {
        if self.claude.is_none() && self.codex.is_none() && self.copilot.is_none() {
            return Err("`agents` has no entry: add `claude`, `codex` or `copilot`".into());
        }
        let checked = |name: &str, agent, entry: Option<Entry>| {
            entry
                .map(AgentPolicy::from)
                .map(|policy| {
                    // A switched-off entry is not checked, so it can be half edited meanwhile.
                    if policy.enabled {
                        policy
                            .selection(agent)
                            .validate()
                            .map_err(|problem| format!("agents.{name}: {problem}"))?;
                    }
                    Ok::<_, String>(policy)
                })
                .transpose()
        };
        Ok(Policy::Multi {
            claude: checked("claude", Agent::Claude, self.claude)?,
            codex: checked("codex", Agent::Codex, self.codex)?,
            copilot: checked("copilot", Agent::Copilot, self.copilot)?,
        })
    }
}

/// Where the user-level policy lives: `$XDG_CONFIG_HOME/jidoka/` or `~/.config/jidoka/`,
/// and `%APPDATA%\jidoka\` on Windows.
pub(crate) fn policy_path_in(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    Some(config_folder_in(var, cfg!(windows))?.join("model-routing.json"))
}

/// Jidoka's per-user configuration folder, for `windows` or for Linux.
pub(crate) fn config_folder_in(
    var: impl Fn(&str) -> Option<OsString>,
    windows: bool,
) -> Option<PathBuf> {
    // A relative folder would put the file wherever the command happens to run, so, as the XDG spec says,
    // it is ignored.
    let set = |name: &str| {
        var(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let base = if windows {
        set("APPDATA")?
    } else {
        set("XDG_CONFIG_HOME").or_else(|| set("HOME").map(|home| home.join(".config")))?
    };
    Some(base.join("jidoka"))
}

/// Reads and checks the policy. No file is `Policy::Off`. A file that cannot be read or is wrong is an
/// error with its path, so routing never quietly does less than the user asked for.
pub(crate) fn read(path: &Path) -> Result<Policy, String> {
    let fail = |problem: String| format!("{}: {problem}", path.display());
    let cannot = |error: io::Error| fail(format!("cannot read the model-routing policy: {error}"));
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => {
            return Err(fail(
                "the model-routing policy is not a regular file".into(),
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Policy::Off),
        Err(error) => return Err(cannot(error)),
    }
    // Bounded while reading, not only by the size seen before: the file can grow in between. The kind is
    // checked again on the open file, so a swap after the check above is still caught.
    let mut text = String::new();
    let mut file = fs::File::open(path).map_err(cannot)?;
    if !file.metadata().map_err(cannot)?.is_file() {
        return Err(fail(
            "the model-routing policy is not a regular file".into(),
        ));
    }
    (&mut file)
        .take(MAX_POLICY_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(cannot)?;
    if text.len() as u64 > MAX_POLICY_BYTES {
        return Err(fail("the model-routing policy is too large".into()));
    }
    let value: Value = serde_json::from_str(&text).map_err(|error| {
        fail(format!(
            "the model-routing policy is not valid JSON: {error}"
        ))
    })?;
    // A switched-off policy is not checked, so a file can be half edited while it is off.
    if value.get("enabled") == Some(&Value::Bool(false)) {
        return Ok(Policy::Off);
    }
    // Read again from the text: the typed form refuses repeated keys, which a parsed value would not show.
    let file: File = serde_json::from_str(&text)
        .map_err(|error| fail(format!("invalid model-routing policy: {error}")))?;
    file.agents
        .into_policy()
        .map_err(|problem| fail(format!("invalid model-routing policy: {problem}")))
}

/// The policy for a run that is starting in `host`, which may be unknown only when nothing is switched on.
pub(crate) fn load(path: &Path, host: Option<Agent>) -> Result<Resolution, String> {
    read(path)?
        .resolve(host)
        .map_err(|problem| format!("{}: {problem}", path.display()))
}

/// The cost-optimised model and effort of each Stage in a starter entry, in workflow order.
#[derive(Serialize)]
struct StarterStages {
    define: ModelChoice,
    build: ModelChoice,
    check: StarterModel,
    finish: ModelChoice,
}

/// A starter Stage model: one choice, or an ordered list written as a `model` array.
#[derive(Serialize)]
#[serde(untagged)]
enum StarterModel {
    One(ModelChoice),
    List { model: Vec<ModelChoice> },
}

/// The stronger models offered for complex Define and Build work.
#[derive(Serialize)]
struct StarterComplex {
    define: ModelChoice,
    build: ModelChoice,
}

/// One agent's starter entry; `enabled` is written only when it is off.
#[derive(Serialize)]
struct StarterEntry {
    #[serde(skip_serializing_if = "is_true")]
    enabled: bool,
    stages: StarterStages,
    complex: StarterComplex,
}

#[derive(Serialize)]
struct StarterAgents {
    #[serde(skip_serializing_if = "Option::is_none")]
    claude: Option<StarterEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    codex: Option<StarterEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    copilot: Option<StarterEntry>,
}

#[derive(Serialize)]
struct StarterFile {
    enabled: bool,
    agents: StarterAgents,
}

fn is_true(value: &bool) -> bool {
    *value
}

fn choice(model: &str, effort: &str) -> ModelChoice {
    ModelChoice {
        model: model.into(),
        effort: Some(effort.into()),
        fallbacks: Vec::new(),
    }
}

fn starter_stages(agent: Agent) -> StarterStages {
    match agent {
        Agent::Claude => StarterStages {
            define: choice("sonnet", "medium"),
            build: choice("sonnet", "medium"),
            check: StarterModel::One(choice("sonnet", "medium")),
            finish: choice("haiku", "low"),
        },
        Agent::Codex => StarterStages {
            define: choice("gpt-6.2-sol", "medium"),
            build: choice("gpt-6.2-sol", "medium"),
            check: StarterModel::List {
                model: vec![
                    choice("gpt-6.3-astra", "medium"),
                    choice("gpt-6.2-astra", "medium"),
                ],
            },
            finish: choice("gpt-6-luna", "low"),
        },
        Agent::Copilot => StarterStages {
            define: choice("claude-sonnet-5.5", "medium"),
            build: choice("claude-sonnet-5.5", "medium"),
            check: StarterModel::List {
                model: vec![
                    choice("gpt-6.3-astra", "medium"),
                    choice("gpt-6.2-astra", "medium"),
                    choice("claude-sonnet-5.5", "medium"),
                ],
            },
            finish: choice("claude-haiku-5.5", "low"),
        },
    }
}

fn starter_complex(agent: Agent) -> StarterComplex {
    let model = match agent {
        Agent::Claude => "opus",
        Agent::Codex => "gpt-6.2-sol",
        Agent::Copilot => "claude-opus-5.5",
    };
    StarterComplex {
        define: choice(model, "high"),
        build: choice(model, "high"),
    }
}

/// A starting policy written by `jidoka doctor --create-model-routing`: an entry routing all four Stages
/// for each agent in `agents`.
fn starter(agents: &[Agent]) -> String {
    let entry = |agent| {
        agents.contains(&agent).then(|| StarterEntry {
            enabled: true,
            stages: starter_stages(agent),
            complex: starter_complex(agent),
        })
    };
    let file = StarterFile {
        enabled: true,
        agents: StarterAgents {
            claude: entry(Agent::Claude),
            codex: entry(Agent::Codex),
            copilot: entry(Agent::Copilot),
        },
    };
    let mut text = serde_json::to_string_pretty(&file).expect("the starter serializes");
    text.push('\n');
    text
}

/// What the user is told about the new starter at `shown`: what was done, then `about` (a sentence on
/// what the starter is, when the caller has one), then how to edit it or switch it off.
pub(crate) fn created_message(shown: &str, about: Option<&str>) -> String {
    let mut message = format!("Created model routing policy {shown}.");
    if let Some(about) = about {
        message.push(' ');
        message.push_str(about);
    }
    message.push_str(" Edit the models and efforts, or set \"enabled\": false to switch it off.");
    message
}

/// Atomically replaces the policy with the starter for `agents`.
pub(crate) fn replace_starter(path: &Path, agents: &[Agent]) -> io::Result<()> {
    let folder = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(folder)?;
    let mut temp = tempfile::NamedTempFile::new_in(folder)?;
    temp.write_all(starter(agents).as_bytes())?;
    temp.persist(path).map_err(|error| error.error)?;
    Ok(())
}

/// Writes the starter for `agents` to `path`, creating its folder. Whatever is already at `path`, even a
/// link that points nowhere, is left alone and `false` is returned.
pub(crate) fn create_starter(path: &Path, agents: &[Agent]) -> io::Result<bool> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => {
            // A half-written starter would look like the user's own file and block every run start.
            if let Err(error) = file.write_all(starter(agents).as_bytes()) {
                drop(file);
                return Err(match fs::remove_file(path) {
                    Ok(()) => error,
                    Err(_) => io::Error::new(
                        error.kind(),
                        format!(
                            "{error}; remove the partly written {} by hand",
                            path.display()
                        ),
                    ),
                });
            }
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        // Windows refuses a folder at `path` with "access denied" rather than "already exists".
        Err(_) if fs::symlink_metadata(path).is_ok() => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
