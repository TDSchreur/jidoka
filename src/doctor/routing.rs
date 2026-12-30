//! The model-routing section of `jidoka doctor`: whether the user's policy can work on this machine.
//! Only the policy file itself can make the report not ready, because only it stops `jidoka run start`.
//! Everything else is a warning or skipped: model routing is optional, and without it a stage uses the
//! session's model. Nothing here changes a file or calls a model; at most it asks an agent for its `--version`.

use super::{Check, Machine, codex_agents, read_doc};
use crate::agent::Agent;
use crate::program::find_program;
use crate::routing::{
    COPILOT_EFFORTS, Coverage, ModelChoice, ModelRouting, Policy, policy_path_in, read,
};
use std::path::Path;

/// The Agent tool's `effort` option first appeared in this Claude Code release.
const CLAUDE_MIN_VERSION: (u32, u32, u32) = (2, 1, 292);
/// The only model names the Agent tool accepts.
const CLAUDE_MODELS: [&str; 4] = ["opus", "sonnet", "haiku", "fable"];
const CLAUDE_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// The routing checks for `agent` (all agents when `None`), as `--agent` on `jidoka doctor` selects. What
/// the policy does for each agent comes from `Policy::coverage`, the same rule `jidoka run start` follows;
/// this only adds what the machine needs.
pub(super) fn checks(
    root: &Path,
    start: &Path,
    machine: &Machine,
    agent: Option<Agent>,
) -> Vec<Check> {
    let Some(path) = policy_path_in(|name| (machine.var)(name)) else {
        return Vec::new();
    };
    let policy = match read(&path) {
        Ok(policy) => policy,
        Err(problem) => {
            return vec![Check::fail(
                "policy",
                problem,
                "Correct the file, or set \"enabled\": false to switch model routing off.",
            )];
        }
    };
    let shown = path.display();
    // The agents to report on: the one asked for, or those the policy is about.
    let agents: Vec<Agent> = match (agent, &policy) {
        (_, Policy::Off) => return Vec::new(),
        (Some(agent), _) => vec![agent],
        (None, Policy::Multi { .. }) => policy
            .configured()
            .into_iter()
            .filter_map(Agent::parse)
            .collect(),
    };
    // Every check says which agent it is about.
    let mut checks = vec![Check::pass(
        "policy",
        format!("{shown} configures {}", policy.configured().join(", ")),
    )];
    for agent in agents {
        let tag = |check: Check| check.for_agent(agent.name());
        match policy.coverage(agent) {
            None => {}
            Some(Coverage::Routed(selection)) => {
                checks.extend(
                    agent_checks(&selection, root, start, machine)
                        .into_iter()
                        .map(tag),
                );
            }
            Some(Coverage::NotRouted(why)) => {
                checks.push(tag(Check::skipped("policy", why.text(agent))));
            }
        }
    }
    checks
}

fn agent_checks(
    selection: &ModelRouting,
    root: &Path,
    start: &Path,
    machine: &Machine,
) -> Vec<Check> {
    match selection.agent {
        Agent::Claude => claude_checks(selection, root, machine),
        Agent::Codex => codex_checks(selection, root, start, machine),
        Agent::Copilot => copilot_checks(selection, root, machine),
    }
}

/// `2.1.318 (Claude Code)` is `(2, 1, 318)`.
pub(super) fn parse_version(output: &str) -> Option<(u32, u32, u32)> {
    output.split_whitespace().find_map(|word| {
        let mut parts = word.trim_start_matches('v').split('.');
        let mut next = || parts.next()?.parse().ok();
        Some((next()?, next()?, next()?))
    })
}

fn version_text((major, minor, patch): (u32, u32, u32)) -> String {
    format!("{major}.{minor}.{patch}")
}

fn host_check(agent: &'static str, machine: &Machine, minimum: Option<(u32, u32, u32)>) -> Check {
    let Some(program) = find_program(agent, &machine.path) else {
        return Check::warning(
            "host",
            format!(
                "`{agent}` is not on PATH, so model routing cannot be applied and every stage uses the session's model"
            ),
            format!("Install the {agent} command line tool and make sure `{agent}` is on PATH."),
        );
    };
    let version = (machine.version)(&program).and_then(|output| parse_version(&output));
    match (version, minimum) {
        (None, _) => Check::skipped(
            "host",
            format!(
                "could not read the version of `{agent}`, so support for model routing was not checked"
            ),
        ),
        (Some(found), Some(minimum)) if found < minimum => Check::warning(
            "host",
            format!(
                "`{agent}` {} is older than {}, the first release with the Agent tool's effort option",
                version_text(found),
                version_text(minimum)
            ),
            format!("Update {agent} to {} or later.", version_text(minimum)),
        ),
        (Some(found), Some(_)) => Check::pass(
            "host",
            format!("`{agent}` {} supports model routing", version_text(found)),
        ),
        (Some(found), None) => Check::skipped(
            "host",
            format!(
                "`{agent}` {} found; Jidoka does not know which release first supports a model and effort per subagent, so the version was not checked",
                version_text(found)
            ),
        ),
    }
}

fn codex_checks(
    selection: &ModelRouting,
    root: &Path,
    start: &Path,
    machine: &Machine,
) -> Vec<Check> {
    let catalog = codex_catalog(machine);
    vec![
        host_check("codex", machine, None),
        codex_model_check(selection, &catalog),
        codex_effort_check(selection, &catalog),
        codex_agents::overrides_check(root, start, machine),
    ]
}

/// A model in the Codex catalog. An empty `efforts` means the catalog does not say which efforts it supports.
struct CodexModel {
    slug: String,
    efforts: Vec<String>,
}

/// The models Codex lists in its own cache, or why they are unknown.
/// The cache is an internal file of Codex, not a stable interface, so any surprise means "unknown".
type CodexCatalog = Result<Vec<CodexModel>, String>;

fn codex_catalog(machine: &Machine) -> CodexCatalog {
    let path = Agent::Codex
        .home(&machine.home, machine.var)
        .join("models_cache.json");
    let shown = path.display();
    let text = read_doc(&path).map_err(|error| format!("could not read {shown}: {error}"))?;
    let unexpected = || format!("{shown} is not in the expected shape");
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|_| unexpected())?;
    let models = json["models"].as_array().ok_or_else(unexpected)?;
    models
        .iter()
        .map(|model| {
            let slug = model["slug"].as_str().ok_or_else(unexpected)?;
            let efforts = model["supported_reasoning_levels"]
                .as_array()
                .map(|levels| {
                    levels
                        .iter()
                        .filter_map(|level| level["effort"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            Ok(CodexModel {
                slug: slug.to_string(),
                efforts,
            })
        })
        .collect()
}

/// The choice of each Stage and each complex choice, labelled "build" or "build (complex)".
///
/// Each choice heads an ordered list, which [`ModelChoice::entries`] walks.
fn routed_lists(selection: &ModelRouting) -> Vec<(String, &ModelChoice)> {
    let stages = selection
        .stages
        .iter()
        .map(|(stage, choice)| (stage.name().to_string(), choice));
    let complex = selection
        .complex
        .iter()
        .map(|(stage, choice)| (format!("{} (complex)", stage.name()), choice));
    stages.chain(complex).collect()
}

/// Every entry of every routed list, labelled by its list; the alternatives are labelled "check #2".
fn routed_choices(selection: &ModelRouting) -> Vec<(String, &ModelChoice)> {
    routed_lists(selection)
        .into_iter()
        .flat_map(|(label, choice)| {
            choice
                .entries()
                .enumerate()
                .map(|(index, entry)| match index {
                    0 => (label.clone(), entry),
                    _ => (format!("{label} #{}", index + 1), entry),
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Judges each list as a whole: Codex refuses an unlisted model, and the next entry is used.
fn codex_model_check(selection: &ModelRouting, catalog: &CodexCatalog) -> Check {
    let models = match catalog {
        Ok(models) => models,
        Err(reason) => {
            return Check::skipped("model", format!("{reason}, so the models were not checked"));
        }
    };
    // Lists with no listed entry, and lists that still have one to fall back on.
    let (mut unusable, mut covered) = (Vec::new(), Vec::new());
    for (label, choice) in routed_lists(selection) {
        let missing: Vec<&str> = choice
            .entries()
            .map(|entry| entry.model.as_str())
            .filter(|name| !models.iter().any(|model| model.slug == *name))
            .collect();
        if missing.is_empty() {
            continue;
        }
        let none_listed = missing.len() == choice.entries().count();
        let line = format!("{label}: {}", missing.join(", "));
        if none_listed {
            unusable.push(line);
        } else {
            covered.push(line);
        }
    }
    let fallback = (!covered.is_empty()).then(|| {
        format!(
            "not in the Codex model catalog (models_cache.json), so a listed entry of the same stage is used instead: {}",
            covered.join("; ")
        )
    });
    if unusable.is_empty() {
        return Check::pass(
            "model",
            fallback.unwrap_or_else(|| {
                "every routed stage uses a model in the Codex model catalog".to_string()
            }),
        );
    }
    let mut message = format!(
        "not in the Codex model catalog (models_cache.json), so Codex may run them on the session's model: {}",
        unusable.join("; ")
    );
    if let Some(fallback) = fallback {
        message.push_str(". Also ");
        message.push_str(&fallback);
    }
    Check::warning(
        "model",
        message,
        "Use a model Codex lists, or run Codex once so it refreshes its catalog.",
    )
}

fn codex_effort_check(selection: &ModelRouting, catalog: &CodexCatalog) -> Check {
    let models = match catalog {
        Ok(models) => models,
        Err(reason) => {
            return Check::skipped(
                "effort",
                format!("{reason}, so the efforts were not checked"),
            );
        }
    };
    let (mut unsupported, mut unset) = (Vec::new(), Vec::new());
    for (label, choice) in routed_choices(selection) {
        // A model missing from the catalog is reported by the model check only.
        let Some(model) = models.iter().find(|model| model.slug == choice.model) else {
            continue;
        };
        let supported = &model.efforts;
        match choice.effort.as_deref() {
            None => unset.push(label),
            // An empty list means the catalog does not say, so there is nothing to compare with.
            Some(effort) if !supported.is_empty() && !supported.iter().any(|s| s == effort) => {
                unsupported.push(format!(
                    "{label}: {effort} ({} supports {})",
                    choice.model,
                    supported.join(", ")
                ));
            }
            Some(_) => {}
        }
    }
    let mut problems = Vec::new();
    if !unsupported.is_empty() {
        problems.push(format!(
            "effort not supported by the model: {}",
            unsupported.join("; ")
        ));
    }
    if !unset.is_empty() {
        problems.push(format!(
            "no effort set, so the model's own default applies, and defaults differ between models: {}",
            unset.join(", ")
        ));
    }
    if problems.is_empty() {
        return Check::pass(
            "effort",
            "every routed stage has an effort its model supports in the Codex model catalog",
        );
    }
    Check::warning(
        "effort",
        problems.join("; "),
        "Set an effort the model supports for each routed stage.",
    )
}

fn copilot_checks(selection: &ModelRouting, root: &Path, machine: &Machine) -> Vec<Check> {
    vec![
        host_check("copilot", machine, None),
        copilot_model_check(selection),
        effort_check(selection, "Copilot CLI", &COPILOT_EFFORTS),
        copilot_overrides_check(root, machine),
    ]
}

/// The policy check already rejects Claude Code aliases, which Copilot CLI would run on the session's model.
/// Which models an account can use is not known to Jidoka, so availability is left to the user.
fn copilot_model_check(selection: &ModelRouting) -> Check {
    let count = selection.stages.len();
    Check::pass(
        "model",
        format!(
            "{count} routed stage(s) name an exact model ID; whether the account can use them is not checked, so compare the models `jidoka run inspect` observed"
        ),
    )
}

fn claude_checks(selection: &ModelRouting, root: &Path, machine: &Machine) -> Vec<Check> {
    vec![
        host_check("claude", machine, Some(CLAUDE_MIN_VERSION)),
        claude_model_check(selection),
        effort_check(selection, "Claude Code", &CLAUDE_EFFORTS),
        claude_overrides_check(root, machine),
    ]
}

fn claude_model_check(selection: &ModelRouting) -> Check {
    let wrong: Vec<String> = routed_choices(selection)
        .into_iter()
        .filter_map(|(label, choice)| {
            let model = &choice.model;
            (!CLAUDE_MODELS.contains(&model.as_str())).then(|| format!("{label}: {model}"))
        })
        .collect();
    if wrong.is_empty() {
        return Check::pass(
            "model",
            "every routed stage uses a model the Agent tool accepts",
        );
    }
    Check::warning(
        "model",
        format!(
            "the Agent tool accepts only {}, not: {}",
            CLAUDE_MODELS.join(", "),
            wrong.join(", ")
        ),
        "Use opus, sonnet, haiku or fable for these stages.",
    )
}

fn effort_check(selection: &ModelRouting, host: &str, accepted: &[&str]) -> Check {
    let (mut unsupported, mut unset) = (Vec::new(), Vec::new());
    for (label, choice) in routed_choices(selection) {
        match choice.effort.as_deref() {
            None => unset.push(label),
            Some(effort) if !accepted.contains(&effort) => {
                unsupported.push(format!("{label}: {effort}"));
            }
            Some(_) => {}
        }
    }
    let mut problems = Vec::new();
    if !unsupported.is_empty() {
        problems.push(format!(
            "unsupported effort ({}): {}",
            accepted.join(", "),
            unsupported.join(", ")
        ));
    }
    if !unset.is_empty() {
        problems.push(format!(
            "no effort set, so the model's own default applies, and defaults differ between models: {}",
            unset.join(", ")
        ));
    }
    if problems.is_empty() {
        return Check::pass(
            "effort",
            format!(
                "every routed stage has an effort {host} accepts; which levels a model offers is not checked"
            ),
        );
    }
    Check::warning(
        "effort",
        problems.join("; "),
        format!(
            "Set effort to one of {} for each routed stage.",
            accepted.join(", ")
        ),
    )
}

/// Where Claude Code settings can set environment variables, besides the environment itself.
fn settings_files(root: &Path, machine: &Machine) -> Vec<(String, std::path::PathBuf)> {
    let home = Agent::Claude.home(&machine.home, machine.var);
    vec![
        ("user settings".into(), home.join("settings.json")),
        (
            "project settings".into(),
            root.join(".claude/settings.json"),
        ),
        (
            "local project settings".into(),
            root.join(".claude/settings.local.json"),
        ),
    ]
}

/// A Copilot CLI setting can require a subagent's model: `subagents.agents.<name>.modelPolicy` set to `required`.
/// A `model` or `effortLevel` without it gives way to what the `task` tool passes, so it is not reported.
fn copilot_overrides_check(root: &Path, machine: &Machine) -> Check {
    let files = [
        Agent::Copilot
            .home(&machine.home, machine.var)
            .join("settings.json"),
        root.join(".github/copilot/settings.json"),
        root.join(".github/copilot/settings.local.json"),
    ];
    let (mut required, mut unreadable) = (Vec::new(), Vec::new());
    for path in files {
        let text = match read_doc(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                unreadable.push(path.display().to_string());
                continue;
            }
        };
        // Copilot's settings files may start with `//` comment lines.
        let json: String = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let Ok(settings) = serde_json::from_str::<serde_json::Value>(&json) else {
            unreadable.push(path.display().to_string());
            continue;
        };
        let Some(agents) = settings["subagents"]["agents"].as_object() else {
            continue;
        };
        for (name, agent) in agents {
            if agent["modelPolicy"].as_str() == Some("required") {
                required.push(format!(
                    "subagents.agents.{name}.modelPolicy=required in {}",
                    path.display()
                ));
            }
        }
    }
    if !required.is_empty() {
        return Check::warning(
            "overrides",
            format!(
                "{}: Copilot can refuse or replace the model the policy routes for that subagent",
                required.join("; ")
            ),
            "Set modelPolicy to \"preferred\" while you use model routing.",
        );
    }
    if !unreadable.is_empty() {
        return Check::skipped(
            "overrides",
            format!(
                "could not read {}, so subagent settings there were not checked",
                unreadable.join(", ")
            ),
        );
    }
    Check::pass(
        "overrides",
        "no Copilot CLI settings file requires a subagent's model",
    )
}

fn claude_overrides_check(root: &Path, machine: &Machine) -> Check {
    const NAMES: [&str; 3] = [
        "CLAUDE_CODE_SUBAGENT_MODEL_FORCE",
        "CLAUDE_CODE_SUBAGENT_MODEL",
        "CLAUDE_CODE_EFFORT_LEVEL",
    ];
    // (source, name, value), environment first.
    let mut found: Vec<(String, &str, String)> = Vec::new();
    let mut unreadable = Vec::new();
    for name in NAMES {
        if let Some(value) = (machine.var)(name).filter(|v| !v.is_empty()) {
            found.push((
                "the environment".into(),
                name,
                value.to_string_lossy().into_owned(),
            ));
        }
    }
    for (source, path) in settings_files(root, machine) {
        let text = match read_doc(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                unreadable.push(path.display().to_string());
                continue;
            }
        };
        let Ok(settings) = serde_json::from_str::<serde_json::Value>(&text) else {
            unreadable.push(path.display().to_string());
            continue;
        };
        for name in NAMES {
            if let Some(value) = settings["env"][name].as_str().filter(|v| !v.is_empty()) {
                found.push((source.clone(), name, value.to_string()));
            }
        }
    }
    let value_of = |name: &str| found.iter().find(|(_, n, _)| *n == name);
    let mut overrides = Vec::new();
    if let (Some((_, _, force)), Some((source, _, model))) = (
        value_of("CLAUDE_CODE_SUBAGENT_MODEL_FORCE"),
        value_of("CLAUDE_CODE_SUBAGENT_MODEL"),
    ) && force == "1"
    {
        overrides.push(format!(
                "CLAUDE_CODE_SUBAGENT_MODEL_FORCE=1 with CLAUDE_CODE_SUBAGENT_MODEL={model} ({source}) puts every subagent on {model}, replacing the policy's models"
            ));
    }
    if let Some((source, _, level)) = value_of("CLAUDE_CODE_EFFORT_LEVEL") {
        overrides.push(format!(
            "CLAUDE_CODE_EFFORT_LEVEL={level} ({source}) replaces the policy's efforts"
        ));
    }
    if !overrides.is_empty() {
        return Check::warning(
            "overrides",
            overrides.join("; "),
            "Unset these variables, or remove them from the settings files, while you use model routing.",
        );
    }
    if !unreadable.is_empty() {
        return Check::skipped(
            "overrides",
            format!(
                "could not read {}, so overrides set there were not checked",
                unreadable.join(", ")
            ),
        );
    }
    Check::pass(
        "overrides",
        "nothing in the environment or the Claude Code settings overrides the policy",
    )
}
