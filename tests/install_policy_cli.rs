//! Installation replaces the policy with defaults for all agents.
mod common;

use std::fs;

#[test]
fn install_replaces_the_policy_with_defaults_for_all_agents() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("config");
    let run = || {
        common::jidoka_in(home.path())
            .args(["install", "--agent", "codex"])
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("XDG_CONFIG_HOME", &config)
            .env("APPDATA", &config)
            .env("CODEX_HOME", home.path().join("codex"))
            .output()
            .unwrap()
    };
    let output = run();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let path = config.join("jidoka").join("model-routing.json");
    let value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(value["enabled"], true);
    type Rows = &'static [(&'static str, &'static str, &'static str)];
    let expected_stages: [(&str, Rows); 3] = [
        (
            "claude",
            &[
                ("define", "sonnet", "medium"),
                ("build", "sonnet", "medium"),
                ("check", "sonnet", "medium"),
                ("finish", "haiku", "low"),
            ],
        ),
        (
            "codex",
            &[
                ("define", "gpt-6.2-sol", "medium"),
                ("build", "gpt-6.2-sol", "medium"),
                ("finish", "gpt-6-luna", "low"),
            ],
        ),
        (
            "copilot",
            &[
                ("define", "claude-sonnet-5.5", "medium"),
                ("build", "claude-sonnet-5.5", "medium"),
                ("finish", "claude-haiku-5.5", "low"),
            ],
        ),
    ];
    for (agent, expected) in expected_stages {
        for &(stage, model, effort) in expected {
            let choice = &value["agents"][agent]["stages"][stage];
            assert_eq!(choice["model"], model, "{agent} {stage}");
            assert_eq!(choice["effort"], effort, "{agent} {stage}");
        }
    }
    assert_eq!(
        value["agents"]["codex"]["stages"]["check"],
        serde_json::json!({"model": "gpt-6.2-sol", "effort": "medium"})
    );
    assert_eq!(
        value["agents"]["copilot"]["stages"]["check"],
        serde_json::json!({"model": [
            {"model": "gpt-6.2-sol", "effort": "medium"},
            {"model": "claude-sonnet-5.5", "effort": "medium"},
        ]})
    );
    for (agent, model) in [
        ("claude", "sonnet"),
        ("codex", "gpt-6.2-sol"),
        ("copilot", "claude-sonnet-5.5"),
    ] {
        let choice = serde_json::json!({"model": model, "effort": "high"});
        assert_eq!(
            value["agents"][agent]["complex"],
            serde_json::json!({"define": choice, "build": choice}),
            "{agent}"
        );
    }
    fs::write(&path, "my existing policy").unwrap();
    assert!(run().status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(&path).unwrap()).unwrap(),
        value
    );
}
