//! Behavior of the policy file through its public interface: `read`, `Policy::resolve`, `load`, the
//! `--agent` option and the starter. Every test writes into its own temporary folder.

use super::*;
use crate::usage::cost::{PRICES, lookup};
use std::fs;

/// Both agents in one file, with settings that differ so a mix-up would show.
const MULTI: &str = r#"{
    "enabled": true,
    "agents": {
        "claude": {
            "stages": {"check": {"model": "opus", "effort": "high"}}
        },
        "codex": {
            "stages": {
                "define": {"model": "gpt-6-astra", "effort": "xhigh"},
                "build": {"model": "gpt-6.1-sol"},
                "finish": {"model": "gpt-6-luna", "effort": "low"}
            }
        }
    }
}"#;

fn write(text: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model-routing.json");
    fs::write(&path, text).unwrap();
    (dir, path)
}

fn load_text(text: &str, host: Option<Agent>) -> Result<Resolution, String> {
    let (_dir, path) = write(text);
    load(&path, host)
}

fn selection(text: &str, host: Option<Agent>) -> ModelRouting {
    load_text(text, host)
        .unwrap()
        .selection
        .expect("a selection")
}

/// The error for a file with this text, which must name the file.
fn read_error(text: &str) -> String {
    let (_dir, path) = write(text);
    let error = read(&path).unwrap_err();
    assert!(error.contains(&path.display().to_string()), "{error}");
    error
}

// --- one file for both agents ------------------------------------------------------------------------

#[test]
fn one_file_holds_independent_per_stage_settings_for_claude_and_codex() {
    let claude = selection(MULTI, Some(Agent::Claude));
    assert_eq!(claude.agent, Agent::Claude);
    assert_eq!(claude.stages[&Stage::Check].model, "opus");
    assert_eq!(claude.stages[&Stage::Check].effort.as_deref(), Some("high"));
    // A Stage left out is not routed.
    assert_eq!(
        claude.stages.keys().copied().collect::<Vec<_>>(),
        [Stage::Check]
    );
    assert_eq!(claude.choice_for(Stage::Build), None);

    let codex = selection(MULTI, Some(Agent::Codex));
    assert_eq!(codex.agent, Agent::Codex);
    assert_eq!(codex.stages[&Stage::Define].model, "gpt-6-astra");
    assert_eq!(
        codex.stages[&Stage::Define].effort.as_deref(),
        Some("xhigh")
    );
    // Effort is optional.
    assert_eq!(codex.stages[&Stage::Build].effort, None);
    assert_eq!(codex.stages.len(), 3);
    // Nothing of the other agent leaks into a selection, and no override is set.
    assert!(codex.overrides.is_empty() && claude.overrides.is_empty());
}

#[test]
fn a_run_records_only_the_selected_agents_stages() {
    let recorded = serde_json::to_value(selection(MULTI, Some(Agent::Codex))).unwrap();
    assert_eq!(
        recorded,
        serde_json::json!({
            "agent": "codex",
            "stages": {
                "define": {"model": "gpt-6-astra", "effort": "xhigh"},
                "build": {"model": "gpt-6.1-sol"},
                "finish": {"model": "gpt-6-luna", "effort": "low"}
            }
        })
    );
}

#[test]
fn a_policy_for_several_agents_needs_to_be_told_which_one_the_run_is_in() {
    let error = load_text(MULTI, None).unwrap_err();
    for expected in [
        "claude, codex",
        "--agent claude",
        "--agent codex",
        "model-routing.json",
    ] {
        assert!(error.contains(expected), "{error}");
    }
    // With every entry switched off there is nothing to choose.
    let off = MULTI.replace("\"stages\"", "\"enabled\": false, \"stages\"");
    assert_eq!(load_text(&off, None).unwrap(), Resolution::default());
}

#[test]
fn an_agent_without_an_entry_is_not_routed_and_is_told_how_to_add_one() {
    let only_claude = r#"{"agents":{"claude":{"stages":{"check":{"model":"opus"}}}}}"#;
    let resolution = load_text(only_claude, Some(Agent::Codex)).unwrap();
    assert_eq!(resolution.selection, None);
    let notice = resolution.notice.unwrap();
    assert!(
        notice.contains("no entry for codex") && notice.contains("\"agents\".\"codex\""),
        "{notice}"
    );
    // Claude's own entry is untouched by that.
    assert!(
        load_text(only_claude, Some(Agent::Claude))
            .unwrap()
            .selection
            .is_some()
    );
}

#[test]
fn a_disabled_entry_routes_nothing_and_is_not_checked() {
    let text = r#"{"agents":{
        "claude":{"stages":{"check":{"model":"opus"}}},
        "codex":{"enabled":false,"stages":{"check":{"model":"not valid"}}}}}"#;
    assert_eq!(
        load_text(text, Some(Agent::Codex)).unwrap(),
        Resolution::default()
    );
    assert!(
        load_text(text, Some(Agent::Claude))
            .unwrap()
            .selection
            .is_some()
    );
}

const COPILOT: &str = r#"{"agents":{"copilot":{"stages":{
    "check":{"model":"claude-opus-4.8","effort":"xhigh"},
    "finish":{"model":"claude-haiku-5.5"}}}}}"#;

#[test]
fn a_copilot_run_records_the_copilot_entry_and_not_another_agents() {
    let both = COPILOT.replace(
        r#"{"agents":{"#,
        r#"{"agents":{"codex":{"stages":{"check":{"model":"gpt-6-astra"}}},"#,
    );
    for text in [COPILOT, both.as_str()] {
        let selection = load_text(text, Some(Agent::Copilot))
            .unwrap()
            .selection
            .unwrap();
        assert_eq!(selection.agent, Agent::Copilot);
        assert_eq!(selection.stages.len(), 2);
        assert_eq!(selection.stages[&Stage::Check].model, "claude-opus-4.8");
        assert_eq!(
            selection.stages[&Stage::Check].effort.as_deref(),
            Some("xhigh")
        );
    }
    // The other agents get nothing from a file that only has a Copilot entry.
    let resolution = load_text(COPILOT, Some(Agent::Claude)).unwrap();
    assert_eq!(resolution.selection, None);
    assert!(resolution.notice.unwrap().contains("no entry for claude"));
    // Several configured agents still need `--agent`.
    assert!(
        load_text(&both, None)
            .unwrap_err()
            .contains("--agent copilot")
    );
}

#[test]
fn copilot_entries_need_exact_model_ids_and_listed_efforts() {
    for (model, effort, problem) in [
        ("sonnet", "low", "Claude Code alias"),
        ("Haiku", "low", "Claude Code alias"),
        ("claude-sonnet-5.5", "ultra", "Effort"),
        ("claude-sonnet-5.5", "Low", "Effort"),
    ] {
        let text = format!(
            r#"{{"agents":{{"copilot":{{"stages":{{"check":{{"model":"{model}","effort":"{effort}"}}}}}}}}}}"#
        );
        let error = read_error(&text);
        assert!(
            error.contains("agents.copilot") && error.contains(problem),
            "{text}: {error}"
        );
    }
    for effort in ["none", "minimal", "low", "medium", "high", "xhigh", "max"] {
        let text = format!(
            r#"{{"agents":{{"copilot":{{"stages":{{"check":{{"model":"auto","effort":"{effort}"}}}}}}}}}}"#
        );
        assert!(
            load_text(&text, Some(Agent::Copilot))
                .unwrap()
                .selection
                .is_some(),
            "{effort}"
        );
    }
    // Claude Code keeps its aliases, and a switched-off Copilot entry is not checked.
    assert!(
        load_text(
            MULTI.replace("opus", "sonnet").as_str(),
            Some(Agent::Claude)
        )
        .unwrap()
        .selection
        .is_some()
    );
    let off = r#"{"agents":{"copilot":{"enabled":false,"stages":{"check":{"model":"sonnet"}}}}}"#;
    assert_eq!(
        load_text(off, Some(Agent::Copilot)).unwrap(),
        Resolution::default()
    );
}

#[test]
fn without_a_policy_file_nothing_is_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model-routing.json");
    assert_eq!(read(&path).unwrap(), Policy::Off);
    for host in [
        None,
        Some(Agent::Claude),
        Some(Agent::Codex),
        Some(Agent::Copilot),
    ] {
        assert_eq!(load(&path, host).unwrap(), Resolution::default());
    }
}

// --- mistakes ---------------------------------------------------------------------------------------

#[test]
fn mistakes_in_the_file_are_errors_that_name_the_file_and_the_problem() {
    for (text, problem) in [
        ("not json", "not valid JSON"),
        ("[]", "invalid"),
        // Unknown fields, Stages and agents, at each level.
        (r#"{"agents":{"claude":{"stages":{}}},"extra":1}"#, "extra"),
        (r#"{"agents":{"claude":{"stages":{},"extra":1}}}"#, "extra"),
        (
            r#"{"agents":{"claude":{"stages":{"check":{"model":"a","extra":1}}}}}"#,
            "extra",
        ),
        (
            r#"{"agents":{"claude":{"stages":{"deploy":{"model":"a"}}}}}"#,
            "deploy",
        ),
        (r#"{"agents":{"gemini":{"stages":{}}}}"#, "gemini"),
        // Unsupported or empty.
        (r#"{"agents":{}}"#, "no entry"),
        (r#"{"agents":[]}"#, "invalid"),
        // Missing parts.
        (r#"{}"#, "agents"),
        (r#"{"agents":{"claude":{}}}"#, "stages"),
        (r#"{"agents":{"claude":{"stages":{"check":{}}}}}"#, "model"),
        // Values.
        (
            r#"{"agents":{"claude":{"stages":{"check":{"model":"a b"}}}}}"#,
            "Model",
        ),
        (
            r#"{"agents":{"claude":{"stages":{"check":{"model":"a","effort":""}}}}}"#,
            "Effort",
        ),
    ] {
        let error = read_error(text);
        assert!(error.contains(problem), "{text}: {error}");
    }
}

#[test]
fn a_broken_policy_stops_a_run_in_any_agent() {
    let broken = r#"{"agents": {"claude": {"typo": 1}}}"#;
    for host in [
        None,
        Some(Agent::Claude),
        Some(Agent::Codex),
        Some(Agent::Copilot),
    ] {
        assert!(load_text(broken, host).is_err(), "{host:?}");
    }
}

// --- the --agent option -----------------------------------------------------------------------------

// --- the starter ------------------------------------------------------------------------------------

#[test]
fn the_dashboard_help_shows_the_claude_code_starter() {
    let help = include_str!("../../../dashboard/help.js");
    let (_, rest) = help
        .split_once(r#"<pre class="help-code"><code>"#)
        .expect("the help has a code example");
    let (example, _) = rest
        .split_once("</code></pre>")
        .expect("the code example ends");
    let parse = |text: &str| serde_json::from_str::<Value>(text).expect("valid JSON");
    assert_eq!(
        parse(example),
        parse(&starter(&[Agent::Claude])),
        "update the model routing example in dashboard/help.js to match the starter"
    );
}

#[test]
fn a_copilot_starter_reviews_on_another_model_and_offers_complex_choices() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model-routing.json");
    assert!(create_starter(&path, &[Agent::Copilot]).unwrap());
    let recorded = load(&path, Some(Agent::Copilot))
        .unwrap()
        .selection
        .expect("the starter routes");
    assert_eq!(recorded.complex.len(), 2);
    // The text `jidoka run inspect` prints for the Stage.
    assert_eq!(
        crate::run::inspect::choice_text(recorded.choice_for(Stage::Check).unwrap()),
        "gpt-6.2-sol, effort medium > claude-sonnet-5.5, effort medium"
    );
}

#[test]
fn no_starter_entry_names_a_premium_model() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model-routing.json");
    let agents = [Agent::Claude, Agent::Codex, Agent::Copilot];
    assert!(create_starter(&path, &agents).unwrap());
    for agent in agents {
        let recorded = load(&path, Some(agent))
            .unwrap()
            .selection
            .expect("the starter routes");
        let choices = recorded.stages.values().chain(recorded.complex.values());
        for entry in choices.flat_map(|choice| choice.entries()) {
            let model = entry.model.as_str();
            assert!(
                !["astra", "fable", "opus"]
                    .iter()
                    .any(|premium| model.contains(premium)),
                "{agent:?}: {model}"
            );
        }
    }
}

#[test]
fn every_exact_openai_and_claude_model_in_the_starter_has_a_price() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model-routing.json");
    let agents = [Agent::Claude, Agent::Codex, Agent::Copilot];
    assert!(create_starter(&path, &agents).unwrap());
    for agent in agents {
        let recorded = load(&path, Some(agent))
            .unwrap()
            .selection
            .expect("the starter routes");
        let choices = recorded.stages.values().chain(recorded.complex.values());
        for entry in choices.flat_map(|choice| choice.entries()) {
            let model = entry.model.as_str();
            assert!(
                crate::routing::CLAUDE_CODE_ALIASES.contains(&model)
                    || lookup(PRICES, model).is_some(),
                "{agent:?}: {model} has no price"
            );
        }
    }
}

#[test]
fn a_starter_for_every_agent_routes_every_stage() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model-routing.json");
    assert!(create_starter(&path, &[Agent::Claude, Agent::Codex, Agent::Copilot]).unwrap());
    assert!(matches!(
        read(&path).unwrap(),
        Policy::Multi {
            claude: Some(_),
            codex: Some(_),
            copilot: Some(_)
        }
    ));
    for agent in [Agent::Claude, Agent::Codex, Agent::Copilot] {
        let recorded = load(&path, Some(agent))
            .unwrap()
            .selection
            .expect("the starter routes");
        assert_eq!(recorded.agent, agent);
        assert_eq!(recorded.stages.len(), 4);
        for stage in [Stage::Define, Stage::Build, Stage::Check, Stage::Finish] {
            let choice = recorded
                .choice_for(stage)
                .unwrap_or_else(|| panic!("{agent:?} {stage:?} is routed"));
            assert!(!choice.model.is_empty(), "{agent:?} {stage:?}");
            let effort = choice
                .effort
                .as_deref()
                .unwrap_or_else(|| panic!("{agent:?} {stage:?} has an effort: {choice:?}"));
            assert!(
                ["low", "medium", "high", "xhigh", "max"].contains(&effort),
                "{agent:?} {stage:?}: {effort}"
            );
        }
    }
    // A run must name its agent.
    assert!(load(&path, None).is_err());
}

#[test]
fn a_starter_is_created_with_its_folder_and_never_replaces_anything() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("jidoka").join("model-routing.json");
    assert!(create_starter(&path, &[Agent::Claude]).unwrap());
    assert!(fs::read_to_string(&path).unwrap().contains("\"agents\""));
    // A second call, even for another agent, leaves the file alone.
    fs::write(&path, "my own policy").unwrap();
    assert!(!create_starter(&path, &[Agent::Codex]).unwrap());
    assert_eq!(fs::read_to_string(&path).unwrap(), "my own policy");
}

#[test]
fn complex_choices_are_optional_validated_and_recorded() {
    let valid = r#"{"agents":{"copilot":{"stages":{"build":{"model":"gpt-6.1-sol"}},"complex":{"build":{"model":"gpt-6-astra","effort":"high"}}}}}"#;
    let routing = selection(valid, Some(Agent::Copilot));
    assert_eq!(routing.complex[&Stage::Build].model, "gpt-6-astra");
    assert!(read_error(&valid.replace("gpt-6-astra", "sonnet")).contains("alias"));
    assert!(read_error(&valid.replace("high", "ultra")).contains("Effort"));
    assert!(
        read_error(&valid.replace("\"complex\":{\"build\"", "\"complex\":{\"finish\""))
            .contains("Complex")
    );
}

// --- ordered model lists ----------------------------------------------------------------------------

fn codex_check(model: &str) -> String {
    format!(r#"{{"agents": {{"codex": {{"stages": {{"check": {{{model}}}}}}}}}}}"#)
}

#[test]
fn a_model_array_is_an_ordered_list_whose_first_entry_is_the_primary_choice() {
    let routing = selection(
        &codex_check(
            r#""model": [{"model": "gpt-6.2-astra", "effort": "medium"}, {"model": "gpt-6-astra"}]"#,
        ),
        Some(Agent::Codex),
    );
    let choice = routing.choice_for(Stage::Check).unwrap();
    assert_eq!(choice.model, "gpt-6.2-astra");
    assert_eq!(choice.effort.as_deref(), Some("medium"));
    assert_eq!(choice.fallbacks.len(), 1);
    assert_eq!(choice.fallbacks[0].model, "gpt-6-astra");
    assert!(routing.allows_model(Stage::Check, "gpt-6-astra"));
}

#[test]
fn invalid_model_arrays_are_refused_naming_the_problem() {
    let entry = |n: usize| format!(r#"{{"model": "gpt-{n}"}}"#);
    let six = (1..=6).map(entry).collect::<Vec<_>>().join(",");
    for (model, expected) in [
        (r#""model": []"#.to_string(), "at least one"),
        (format!(r#""model": [{six}]"#), "at most 5"),
        (
            r#""model": [{"model": "a"}, {"model": "a", "effort": "low"}]"#.to_string(),
            "Entry 2 repeats model",
        ),
        (
            r#""model": [{"model": "a"}], "effort": "low""#.to_string(),
            "beside a `model` array",
        ),
        (
            r#""model": [{"model": "a"}, {"model": "b c"}]"#.to_string(),
            "Entry 2",
        ),
        (
            r#""model": [{"effort": "low"}]"#.to_string(),
            "model entry 1",
        ),
        (r#""model": 3"#.to_string(), "string or an array"),
    ] {
        let error = read_error(&codex_check(&model));
        assert!(error.contains(expected), "{expected}: {error}");
    }
}

#[test]
fn every_entry_of_a_copilot_list_gets_the_copilot_checks() {
    let text = r#"{"agents": {"copilot": {"stages": {"check": {"model": [{"model": "gpt-6.2-astra"}, {"model": "sonnet"}]}}}}}"#;
    assert!(read_error(text).contains("Claude Code alias"));
}

#[test]
fn a_copilot_list_error_names_the_entry_and_a_single_entry_does_not() {
    let list = r#"{"agents": {"copilot": {"stages": {"check": {"model": [{"model": "gpt-6.2-astra"}, {"model": "claude-sonnet-5.5", "effort": "ultra"}]}}}}}"#;
    assert!(read_error(list).contains("Entry 2: Effort"));
    let single = r#"{"agents": {"copilot": {"stages": {"check": {"model": "sonnet"}}}}}"#;
    assert!(!read_error(single).contains("Entry"));
}
