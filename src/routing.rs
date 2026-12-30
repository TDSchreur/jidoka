//! Model routing: which model and effort each Stage should use, recorded on a run when it starts.
//! "Routing" alone already means workflow selection in this repository, so this is always model routing.
//! The record holds only the per-Stage models of the agent the run started in. The coordinating session
//! is not routed.

use crate::{agent::Agent, run::Stage};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod policy;
pub(crate) use policy::{
    Coverage, POLICY_ORDER, Policy, Resolution, config_folder_in, create_starter, created_message,
    load, parse_start_options, policy_path_in, read, replace_starter,
};

/// A Stage's model and effort, with the ordered alternatives to try when the host does not accept it.
/// Model and effort are free text: Jidoka keeps no list of valid models. Copilot CLI entries get a few
/// extra checks (see `validate_for_copilot`), because it ignores what it does not know. The model and
/// effort are the primary (first) choice, which is what a single choice means everywhere it is shown.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelChoice {
    pub(crate) model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) effort: Option<String>,
    /// The second, third, ... choice. Alternatives have none of their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) fallbacks: Vec<ModelChoice>,
}

/// Most entries (the primary choice and its alternatives) a Stage's list can have.
pub(crate) const MAX_ENTRIES: usize = 5;

/// The selection recorded on a run.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelRouting {
    /// The coding agent the selection is for.
    pub(crate) agent: Agent,
    /// The policy's model per Stage, as it was when the run started. A Stage left out is not routed.
    pub(crate) stages: BTreeMap<Stage, ModelChoice>,
    /// Choices made for this run by hand; they win over `stages` and leave it untouched.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) overrides: BTreeMap<Stage, ModelChoice>,
    /// Previously assigned choices, retained so aggregate usage can be interpreted honestly.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) prior_choices: BTreeMap<Stage, Vec<ModelChoice>>,
    /// Optional choices offered for complex Define and Build work.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) complex: BTreeMap<Stage, ModelChoice>,
}

/// Whether an observed model id is the model that was requested. A requested alias is a whole part of the
/// id (`sonnet` in `claude-sonnet-5-5`); a version is not cut (`gpt-6` is not in `gpt-6.1-sol`).
pub(crate) const WARNING_PREFIX: &str = "Model routing warning: ";

pub(crate) fn model_matches(requested: &str, observed: &str) -> bool {
    let (requested, observed) = (
        requested.to_ascii_lowercase(),
        observed.to_ascii_lowercase(),
    );
    let boundary = |c: Option<char>| c.is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '.'));
    !requested.is_empty()
        && observed.match_indices(&requested).any(|(start, _)| {
            boundary(observed[..start].chars().next_back())
                && boundary(observed[start + requested.len()..].chars().next())
        })
}

/// Longest model or effort text. They are shown in a terminal and handed to agents, so they stay short.
const MAX_TEXT: usize = 64;
/// Bound the run record while allowing multiple deliberate routing changes per stage.
pub(crate) const MAX_PRIOR_CHOICES: usize = 32;

fn check_text(name: &str, value: &str) -> Result<(), String> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '-');
    if value.is_empty() || value.len() > MAX_TEXT || !value.chars().all(allowed) {
        return Err(format!(
            "{name} must be 1 to {MAX_TEXT} characters from letters, digits and . _ : / -"
        ));
    }
    Ok(())
}

/// The model id Codex logs for automatic approval reviews.
const CODEX_GUARDIAN_MODEL: &str = "codex-auto-review";

impl ModelRouting {
    /// Whether usage of this model can appear in the model routing comparison.
    pub(crate) fn counts_model_usage(&self, model: &str) -> bool {
        // Guardian reviews are automatic even when logged inside a subagent session.
        self.agent != Agent::Codex || !model.eq_ignore_ascii_case(CODEX_GUARDIAN_MODEL)
    }

    /// The model for `stage`: this run's override if it has one, otherwise the policy's choice.
    pub(crate) fn choice_for(&self, stage: Stage) -> Option<&ModelChoice> {
        self.overrides
            .get(&stage)
            .or_else(|| self.stages.get(&stage))
    }

    /// The effective choice, raising known lower efforts for a Build rework.
    pub(crate) fn effective(&self, stage: Stage, rework: Option<u32>) -> Option<ModelChoice> {
        let mut choice = self.choice_for(stage)?.clone();
        if stage == Stage::Build && rework.is_some() {
            let lower = match self.agent {
                Agent::Claude => &["low", "medium"][..],
                Agent::Codex => &["minimal", "low", "medium"][..],
                Agent::Copilot => &["none", "minimal", "low", "medium"][..],
            };
            let raise = |entry: &mut ModelChoice| {
                if entry.effort.as_deref().is_none_or(|e| lower.contains(&e)) {
                    entry.effort = Some("high".into());
                }
            };
            raise(&mut choice);
            choice.fallbacks.iter_mut().for_each(raise);
        }
        Some(choice)
    }

    /// Models permitted in a stage's aggregate usage, including Finish CI repairs.
    pub(crate) fn allows_model(&self, stage: Stage, model: &str) -> bool {
        let assigned = |stage| {
            self.choice_for(stage)
                .into_iter()
                .chain(self.prior_choices.get(&stage).into_iter().flatten())
                .flat_map(ModelChoice::entries)
                .any(|entry| model_matches(&entry.model, model))
        };
        assigned(stage) || (stage == Stage::Finish && assigned(Stage::Build))
    }

    /// The rules every selection follows, whether the CLI resolved it or the API received it.
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self
            .complex
            .keys()
            .any(|stage| !matches!(stage, Stage::Define | Stage::Build))
        {
            return Err("Complex choices may only name define or build".into());
        }
        if self
            .prior_choices
            .values()
            .any(|choices| choices.len() > MAX_PRIOR_CHOICES)
        {
            return Err(format!(
                "A stage can have at most {MAX_PRIOR_CHOICES} prior model choices"
            ));
        }
        for choice in self
            .prior_choices
            .values()
            .flatten()
            .chain(self.stages.values())
            .chain(self.overrides.values())
            .chain(self.complex.values())
        {
            choice.validate()?;
            if self.agent == Agent::Copilot {
                let listed = !choice.fallbacks.is_empty();
                for (index, entry) in choice.entries().enumerate() {
                    entry.validate_for_copilot().map_err(|problem| {
                        if listed {
                            format!("Entry {}: {problem}", index + 1)
                        } else {
                            problem
                        }
                    })?;
                }
            }
        }
        Ok(())
    }
}

impl ModelChoice {
    /// The ordered entries: the primary choice, then its alternatives.
    pub(crate) fn entries(&self) -> impl Iterator<Item = &ModelChoice> {
        std::iter::once(self).chain(&self.fallbacks)
    }

    /// A list of entries in order; the first becomes the primary choice. Each entry must be a plain choice.
    pub(crate) fn from_entries(entries: Vec<ModelChoice>) -> Result<Self, String> {
        let mut entries = entries.into_iter();
        let mut choice = entries
            .next()
            .ok_or("A model list needs at least one entry")?;
        choice.fallbacks = entries.collect();
        choice.validate()?;
        Ok(choice)
    }

    /// Text rules for every entry, then the list rules: 1 to `MAX_ENTRIES` entries, no model twice.
    fn validate(&self) -> Result<(), String> {
        let count = 1 + self.fallbacks.len();
        if count > MAX_ENTRIES {
            return Err(format!(
                "A model list has at most {MAX_ENTRIES} entries, found {count}"
            ));
        }
        for (index, entry) in self.entries().enumerate() {
            let position = index + 1;
            if !entry.fallbacks.is_empty() && index > 0 {
                return Err(format!(
                    "Entry {position} cannot have alternatives of its own"
                ));
            }
            check_text("Model", &entry.model)
                .map_err(|problem| format!("Entry {position}: {problem}"))?;
            if let Some(effort) = &entry.effort {
                check_text("Effort", effort)
                    .map_err(|problem| format!("Entry {position}: {problem}"))?;
            }
            if let Some(first) = self
                .entries()
                .take(index)
                .position(|other| other.model == entry.model)
            {
                return Err(format!(
                    "Entry {position} repeats model {:?} of entry {}",
                    entry.model,
                    first + 1
                ));
            }
        }
        Ok(())
    }

    /// Parses `<model>[:<effort>]`, or a comma-separated ordered list of them, as given to `--model-routing`.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let entries = text
            .split(',')
            .map(|part| {
                let (model, effort) = match part.split_once(':') {
                    Some((model, effort)) => (model, Some(effort)),
                    None => (part, None),
                };
                Self {
                    model: model.to_string(),
                    effort: effort.map(str::to_string),
                    fallbacks: Vec::new(),
                }
            })
            .collect();
        Self::from_entries(entries)
    }
}

/// The reasoning efforts Copilot CLI lists for `--reasoning-effort`; any other text is silently ignored.
pub(crate) const COPILOT_EFFORTS: [&str; 7] =
    ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
/// Claude Code's subagent aliases. Copilot CLI takes exact model IDs and quietly runs an unknown name on the session's model.
const CLAUDE_CODE_ALIASES: [&str; 4] = ["opus", "sonnet", "haiku", "fable"];

impl ModelChoice {
    /// What Copilot CLI needs on top of the shared rules: a model ID, not a Claude Code alias, and an effort it lists.
    fn validate_for_copilot(&self) -> Result<(), String> {
        let alias = self.model.to_ascii_lowercase();
        if CLAUDE_CODE_ALIASES.contains(&alias.as_str()) {
            return Err(format!(
                "Model {:?} is a Claude Code alias; Copilot CLI needs an exact model ID such as claude-sonnet-5.5, and runs an unknown name on the session's model",
                self.model
            ));
        }
        match self.effort.as_deref() {
            Some(effort) if !COPILOT_EFFORTS.contains(&effort) => Err(format!(
                "Effort {effort:?} is not one Copilot CLI accepts ({})",
                COPILOT_EFFORTS.join(", ")
            )),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_requested_model_matches_an_observed_id_by_whole_parts() {
        for (requested, observed) in [
            ("sonnet", "claude-sonnet-5-5"),
            ("opus", "claude-opus-5-5"),
            ("OPUS", "claude-opus-4-8"),
            ("haiku", "claude-haiku-5-5"),
            ("gpt-6.1-sol", "gpt-6.1-sol"),
            ("gpt-6-astra", "gpt-6-astra"),
        ] {
            assert!(
                model_matches(requested, observed),
                "{requested} / {observed}"
            );
        }
        for (requested, observed) in [
            ("opus", "claude-sonnet-5-5"),
            ("gpt-6", "gpt-6.1-sol"),
            ("son", "claude-sonnet-5-5"),
            ("", "claude-sonnet-5-5"),
        ] {
            assert!(
                !model_matches(requested, observed),
                "{requested} / {observed}"
            );
        }
    }

    #[test]
    fn rework_raises_every_entry_and_usage_of_any_entry_is_allowed() {
        let routing = ModelRouting {
            agent: Agent::Codex,
            stages: BTreeMap::from([(
                Stage::Build,
                ModelChoice::parse("gpt-6.2-sol:medium,gpt-6-astra:xhigh").unwrap(),
            )]),
            overrides: BTreeMap::new(),
            prior_choices: BTreeMap::new(),
            complex: BTreeMap::new(),
        };
        let raised = routing.effective(Stage::Build, Some(1)).unwrap();
        assert_eq!(raised.effort.as_deref(), Some("high"));
        assert_eq!(raised.fallbacks[0].effort.as_deref(), Some("xhigh"));
        assert!(routing.allows_model(Stage::Build, "gpt-6-astra"));
        assert!(!routing.allows_model(Stage::Build, "gpt-6"));
    }
}
