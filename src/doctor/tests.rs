use super::*;
use crate::git::fixture::{TestGit, run_git as git};
use crate::install::bundled_skill_names;
use std::collections::HashMap;
use tempfile::TempDir;

/// A project, a home folder and a `PATH` folder, all temporary.
struct World {
    project: TempDir,
    home: TempDir,
    bin: TempDir,
    vars: HashMap<String, OsString>,
    /// What each agent's program prints for `--version`.
    versions: HashMap<String, String>,
    /// What `rustup target list --installed` prints; `None` when rustup is not available.
    rustup_targets: Option<String>,
}

fn program(bin: &Path, name: &str) {
    let file = bin.join(if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    });
    fs::write(&file, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn install_skills(root: &Path) {
    for file in bundled_skill_files() {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "file").unwrap();
    }
}

const AGENTS_MD: &str =
    "# Project\n\n## Commands\n\n- Test: `cargo test`\n- Lint: `cargo clippy -- -D warnings`\n";

impl World {
    /// A ready project (repository, origin, base branch, setup docs, commands) with `cargo` on PATH and nothing else.
    fn ready() -> Self {
        let world = Self {
            project: tempfile::tempdir().unwrap(),
            home: tempfile::tempdir().unwrap(),
            bin: tempfile::tempdir().unwrap(),
            vars: HashMap::new(),
            versions: HashMap::new(),
            rustup_targets: None,
        };
        let dir = world.project.path();
        git(dir, &["init", "-q"]);
        git(
            dir,
            &["remote", "add", "origin", "https://example.com/repo.git"],
        );
        git(
            dir,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/develop",
            ],
        );
        fs::create_dir_all(dir.join(".jidoka/agents")).unwrap();
        fs::write(dir.join(".jidoka/agents/issue-tracker.md"), "tracker").unwrap();
        fs::write(dir.join("AGENTS.md"), AGENTS_MD).unwrap();
        fs::write(
            dir.join(".jidoka/jidoka.toml"),
            "[verify]\ncommand = [\"cargo\", \"test\"]\n",
        )
        .unwrap();
        program(world.bin.path(), "cargo");
        world
    }

    /// Makes `agent` usable: its command on PATH and its skills in the default folder.
    fn with_agent(self, agent: Agent) -> Self {
        program(self.bin.path(), agent.name());
        let root = skills_root(agent, self.home.path(), |name| self.vars.get(name).cloned());
        install_skills(&root);
        self
    }

    fn report(&self, agent: Option<Agent>) -> Report {
        self.report_from(self.project.path(), agent)
    }

    /// The report of a doctor run started in `start`.
    fn report_from(&self, start: &Path, agent: Option<Agent>) -> Report {
        let machine = Machine {
            home: self.home.path().to_path_buf(),
            path: self.bin.path().into(),
            var: &|name| self.vars.get(name).cloned(),

            version: &|program| {
                let name = program.file_stem()?.to_str()?;
                self.versions.get(name).cloned()
            },
            rustup_targets: &|_, _| self.rustup_targets.clone(),
            git: &TestGit::default(),
        };
        diagnose(start, agent, &machine)
    }
}

fn project_check<'a>(report: &'a Report, id: &str) -> &'a Check {
    report
        .project
        .iter()
        .find(|check| check.id == id)
        .unwrap_or_else(|| panic!("no {id} check"))
}

fn agent<'a>(report: &'a Report, id: &str) -> &'a AgentReport {
    report.agents.iter().find(|a| a.id == id).unwrap()
}

#[test]
fn a_ready_project_with_one_usable_agent_passes() {
    let report = World::ready().with_agent(Agent::Claude).report(None);
    assert!(report.ok, "{}", render(&report));
    // The optional contract-diff command is not configured, which skips its check.
    let (compat, others): (Vec<&Check>, Vec<&Check>) = report
        .project
        .iter()
        .partition(|check| check.id == "compat-command");
    assert!(others.into_iter().all(Check::passed));
    assert_eq!(compat[0].status, Status::Skipped);
    assert!(agent(&report, "claude").usable);
    assert!(!agent(&report, "codex").usable);
    assert!(
        project_check(&report, "base-branch")
            .message
            .contains("develop")
    );
}

#[test]
fn a_missing_or_wrong_verify_command_warns_with_the_fix_but_does_not_block() {
    let world = World::ready().with_agent(Agent::Claude);
    assert!(
        project_check(&world.report(None), "verify-command")
            .message
            .contains("`cargo test`")
    );
    for contents in [None, Some("[verify]\nticket = [\"cargo\", \"test\"]\n")] {
        let path = world.project.path().join(".jidoka/jidoka.toml");
        match contents {
            None => fs::remove_file(&path).unwrap(),
            Some(text) => fs::write(&path, text).unwrap(),
        }
        let report = world.report(None);
        let check = project_check(&report, "verify-command");
        assert_eq!(check.status, Status::Warning, "{contents:?}");
        assert!(check.fix.as_deref().unwrap().contains("[verify]"));
        assert!(report.ok, "{}", render(&report));
    }
}

#[test]
fn a_compat_command_is_optional_and_a_wrong_one_warns_without_blocking() {
    let world = World::ready().with_agent(Agent::Claude);
    let report = world.report(None);
    assert_eq!(
        project_check(&report, "compat-command").status,
        Status::Skipped
    );
    let path = world.project.path().join(".jidoka/jidoka.toml");
    let verify = fs::read_to_string(&path).unwrap();
    for (compat, status) in [
        ("command = [\"oasdiff\", \"{base}:api.yaml\"]", Status::Pass),
        ("command = []", Status::Warning),
    ] {
        fs::write(&path, format!("{verify}\n[compat]\n{compat}\n")).unwrap();
        let report = world.report(None);
        let check = project_check(&report, "compat-command");
        assert_eq!(check.status, status, "{compat}: {}", check.message);
        match status {
            Status::Pass => assert!(check.message.contains("`oasdiff {base}:api.yaml`")),
            _ => assert!(check.fix.as_deref().unwrap().contains("[compat]")),
        }
        assert!(report.ok, "{}", render(&report));
        assert_eq!(
            project_check(&report, "verify-command").status,
            Status::Pass
        );
    }
}

#[test]
fn without_any_usable_agent_the_report_is_not_ok_and_says_how_to_fix_each() {
    let report = World::ready().report(None);
    assert!(!report.ok);
    for a in &report.agents {
        assert!(!a.usable);
        let fixes: Vec<_> = a.checks.iter().filter_map(|c| c.fix.as_deref()).collect();
        assert!(
            fixes
                .iter()
                .any(|fix| fix.contains(&format!("jidoka install --agent {}", a.id))),
            "{fixes:?}"
        );
    }
}

#[test]
fn an_agent_needs_both_its_command_and_every_bundled_skill() {
    let world = World::ready().with_agent(Agent::Claude);
    let skill =
        skills_root(Agent::Claude, world.home.path(), |_| None).join(bundled_skill_names()[0]);
    fs::remove_dir_all(skill).unwrap();
    let report = world.report(Some(Agent::Claude));
    assert!(!report.ok);
    let skills = &agent(&report, "claude").checks[1];
    assert_eq!(skills.status, Status::Missing);
    assert!(skills.message.contains(bundled_skill_names()[0]));

    // A skill that lost one of its other files is incomplete too.
    let world = World::ready().with_agent(Agent::Claude);
    let root = skills_root(Agent::Claude, world.home.path(), |_| None);
    let extra = bundled_skill_files()
        .find(|file| !file.ends_with("/SKILL.md"))
        .expect("a skill ships more than SKILL.md");
    fs::remove_file(root.join(extra)).unwrap();
    let report = world.report(Some(Agent::Claude));
    assert_eq!(agent(&report, "claude").checks[1].status, Status::Missing);
    assert!(
        agent(&report, "claude").checks[1]
            .message
            .contains(extra.split('/').next().unwrap())
    );

    let world = World::ready();
    install_skills(&skills_root(Agent::Codex, world.home.path(), |_| None));
    let report = world.report(Some(Agent::Codex));
    assert!(!report.ok);
    assert_eq!(
        agent(&report, "codex").checks[0].status,
        Status::Missing,
        "no codex command"
    );
}

#[test]
fn skills_are_looked_up_where_install_would_put_them() {
    let mut world = World::ready();
    let custom = tempfile::tempdir().unwrap();
    world
        .vars
        .insert("CLAUDE_CONFIG_DIR".into(), custom.path().into());
    world
        .vars
        .insert("CODEX_HOME".into(), custom.path().join("codex").into());
    world
        .vars
        .insert("COPILOT_HOME".into(), custom.path().join("copilot").into());
    let world = world
        .with_agent(Agent::Claude)
        .with_agent(Agent::Codex)
        .with_agent(Agent::Copilot);
    assert!(
        custom
            .path()
            .join("skills")
            .join(bundled_skill_names()[0])
            .is_dir()
    );
    assert!(custom.path().join("codex/skills").is_dir());
    assert!(custom.path().join("copilot/skills").is_dir());
    assert!(!world.home.path().join(".claude").exists());
    assert!(!world.home.path().join(".copilot").exists());
    let report = world.report(None);
    assert!(agent(&report, "claude").usable);
    assert!(agent(&report, "codex").usable);
    assert!(agent(&report, "copilot").usable);
}

/// A machine where git cannot be started.
struct NoGit;

impl Git for NoGit {
    fn git(&self, _: &Path, _: &[&str]) -> Result<String, String> {
        Err("git could not be started: not found".into())
    }
}

#[test]
fn project_problems_are_named_with_a_fix_and_make_the_report_not_ok() {
    // Nothing but an empty folder.
    let world = World::ready().with_agent(Agent::Claude);
    let empty = tempfile::tempdir().unwrap();
    let machine = Machine {
        home: world.home.path().into(),
        path: world.bin.path().into(),
        var: &|_| None,

        version: &|_| None,
        rustup_targets: &|_, _| None,
        git: &TestGit::default(),
    };
    let report = diagnose(empty.path(), Some(Agent::Claude), &machine);
    assert!(!report.ok);
    assert_eq!(project_check(&report, "git").status, Status::Fail);

    let no_git = World::ready().with_agent(Agent::Claude);
    let machine = Machine {
        home: no_git.home.path().into(),
        path: no_git.bin.path().into(),
        var: &|_| None,
        version: &|_| None,
        rustup_targets: &|_, _| None,
        git: &NoGit,
    };
    let report = diagnose(no_git.project.path(), Some(Agent::Claude), &machine);
    assert!(!report.ok);
    assert_eq!(
        project_check(&report, "git").message,
        "git is not available"
    );

    let no_origin = World::ready().with_agent(Agent::Claude);
    git(no_origin.project.path(), &["remote", "remove", "origin"]);
    let report = no_origin.report(None);
    assert!(!report.ok);
    assert_eq!(project_check(&report, "origin").status, Status::Fail);
    assert!(
        project_check(&report, "origin")
            .fix
            .as_ref()
            .unwrap()
            .contains("git remote add origin")
    );

    let no_base = World::ready().with_agent(Agent::Claude);
    git(
        no_base.project.path(),
        &["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"],
    );
    let report = no_base.report(None);
    assert!(!report.ok);
    assert_eq!(
        project_check(&report, "base-branch").status,
        Status::Missing
    );
    assert!(
        project_check(&report, "base-branch")
            .fix
            .as_ref()
            .unwrap()
            .contains("set-head")
    );
}

#[test]
fn doctor_changes_nothing() {
    fn snapshot(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                snapshot(&path, out);
            } else {
                out.push((path.clone(), fs::read(&path).unwrap()));
            }
        }
    }
    let world = World::ready().with_agent(Agent::Claude);
    let take = || {
        let mut all = Vec::new();
        for dir in [world.project.path(), world.home.path(), world.bin.path()] {
            snapshot(dir, &mut all);
        }
        all
    };
    let before = take();
    world.report(None);
    assert_eq!(before, take());
}

#[test]
fn the_json_report_has_lowercase_statuses_and_fixes_only_where_needed() {
    let report = World::ready().with_agent(Agent::Claude).report(None);
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["project"][0]["id"], "git");
    assert_eq!(json["project"][0]["status"], "pass");
    assert!(json["project"][0].get("fix").is_none());
    let codex = json["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "codex")
        .unwrap();
    assert_eq!(codex["usable"], false);
    assert_eq!(codex["checks"][0]["status"], "missing");
    assert!(
        codex["checks"][0]["fix"]
            .as_str()
            .unwrap()
            .contains("codex")
    );
}

fn write_record(world: &mut World, version: &str) {
    let base = world.home.path().join("cfg");
    world
        .vars
        .insert("XDG_CONFIG_HOME".into(), base.clone().into());
    world.vars.insert("APPDATA".into(), base.into());
    let path = crate::install_record::path_in(|name| world.vars.get(name).cloned()).unwrap();
    let record = crate::install_record::InstallRecord {
        version: version.into(),
        agents: vec![],
    };
    crate::install_record::write(&path, &record).unwrap();
}

#[test]
fn a_record_behind_the_binary_is_reported_outdated_with_the_fix() {
    for version in ["0.0.1", ""] {
        let mut world = World::ready().with_agent(Agent::Claude);
        write_record(&mut world, version);
        let report = world.report(Some(Agent::Claude));
        let check = project_check(&report, "skills-version");
        assert_eq!(check.status, Status::Warning, "{version:?}");
        assert!(check.message.contains("outdated"));
        assert!(check.message.contains(env!("CARGO_PKG_VERSION")));
        let fix = check.fix.as_deref().unwrap();
        assert!(fix.contains("jidoka install") && fix.contains("any `jidoka` command"));
        assert!(report.ok, "a warning never blocks");
        let json = serde_json::to_value(&report).unwrap();
        assert!(
            json["project"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| { c["id"] == "skills-version" && c["status"] == "warning" })
        );
    }
}

#[test]
fn the_text_report_shows_status_and_fix_per_line() {
    let text = render(&World::ready().with_agent(Agent::Claude).report(None));
    assert!(text.contains("pass     git:"));
    assert!(text.contains("missing  executable: `codex` is not on PATH"));
    assert!(text.contains("Fix: Run `jidoka install --agent codex`."));
    assert!(text.contains("claude: usable") && text.contains("codex: not usable"));
    assert!(text.contains("Ready"));
}

// The check does not run on Windows.
#[cfg(not(windows))]
#[test]
fn windows_lint_asks_rustup_about_the_project_root() {
    let world = World::ready();
    let root = world.project.path();
    fs::write(root.join("Cargo.toml"), "").unwrap();
    let subfolder = root.join("src");
    fs::create_dir(&subfolder).unwrap();
    let asked = std::cell::RefCell::new(None);
    let machine = Machine {
        home: world.home.path().into(),
        path: world.bin.path().into(),
        var: &|_| None,
        version: &|_| None,
        rustup_targets: &|_, folder| {
            asked.replace(Some(folder.to_path_buf()));
            None
        },
        git: &TestGit::default(),
    };
    diagnose(&subfolder, None, &machine);
    let asked = asked.into_inner().expect("rustup was not asked");
    assert_eq!(asked.canonicalize().unwrap(), root.canonicalize().unwrap());
}

#[test]
fn creating_the_policy_covers_every_agent_unless_one_is_named() {
    let error = |args: &[&str]| parse_args(args).unwrap_err();
    let both = parse_args(&["--create-model-routing"]).unwrap();
    assert_eq!(
        both.create_model_routing,
        Some(vec![Agent::Claude, Agent::Codex, Agent::Copilot])
    );
    let copilot = parse_args(&["--create-model-routing", "--agent", "copilot"]).unwrap();
    assert_eq!(copilot.create_model_routing, Some(vec![Agent::Copilot]));
    assert!(error(&["--create-model-routing", "--agent", "gemini"]).contains("Unknown agent"));
}

impl World {
    /// What `--create-model-routing` does on this fake machine.
    fn create_model_routing(&self, agents: &[Agent]) -> Result<String, String> {
        let machine = Machine {
            home: self.home.path().to_path_buf(),
            path: self.bin.path().into(),
            var: &|name| self.vars.get(name).cloned(),

            version: &|_| None,
            rustup_targets: &|_, _| None,
            git: &TestGit::default(),
        };
        create_model_routing(agents, &machine)
    }
}

#[test]
fn doctor_creates_a_starter_policy_for_the_agent_and_then_checks_it() {
    let world = World::ready().claude_ready().with_config_folder();
    let message = world.create_model_routing(&[Agent::Claude]).unwrap();
    // Built part by part, so the separators are the ones the message shows on every system.
    let path = world
        .home
        .path()
        .join("config")
        .join("jidoka")
        .join("model-routing.json");
    assert!(path.is_file(), "{message}");
    assert!(message.contains(&path.display().to_string()), "{message}");
    assert!(
        message.contains("check") && message.contains("enabled"),
        "{message}"
    );
    // The next report already sees the file, and it passes every check.
    let report = world.report(None);
    assert!(report.ok, "{}", render(&report));
    assert!(
        report.model_routing.iter().all(Check::passed),
        "{}",
        render(&report)
    );
    // Created for Codex, the policy names Codex.
    let read = |world: &World| {
        fs::read_to_string(world.home.path().join("config/jidoka/model-routing.json")).unwrap()
    };
    let text = read(&world);
    assert!(
        text.contains("\"claude\"") && !text.contains("\"codex\""),
        "{text}"
    );
    // For Codex only, and for both agents in one file.
    let codex = World::ready().with_config_folder();
    codex.create_model_routing(&[Agent::Codex]).unwrap();
    let text = read(&codex);
    assert!(
        text.contains("\"codex\"") && !text.contains("\"claude\""),
        "{text}"
    );
    let both = World::ready().with_config_folder();
    let message = both
        .create_model_routing(&[Agent::Claude, Agent::Codex])
        .unwrap();
    assert!(message.contains("claude and codex"), "{message}");
    let text = read(&both);
    assert!(
        text.contains("\"claude\"") && text.contains("\"codex\""),
        "{text}"
    );
}

#[test]
fn doctor_leaves_an_existing_policy_alone_and_says_so() {
    let world = World::ready().claude_ready().with_policy(CLAUDE_POLICY);
    let path = world.home.path().join("config/jidoka/model-routing.json");
    let message = world.create_model_routing(&[Agent::Claude]).unwrap();
    assert!(
        message.contains("already exists") && message.contains("unchanged"),
        "{message}"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), CLAUDE_POLICY);
}

// --- one policy file for several agents ---------------------------------------------------------

/// Claude and Codex in one file, with different models.
const BOTH_POLICY: &str = r#"{"agents":{
    "claude":{"stages":{"check":{"model":"opus","effort":"high"}}},
    "codex":{"stages":{"check":{"model":"gpt-6-astra","effort":"high"}}}}}"#;

fn tagged<'a>(report: &'a Report, agent: &str) -> Vec<&'a Check> {
    report
        .model_routing
        .iter()
        .filter(|c| c.agent == Some(agent))
        .collect()
}

#[test]
fn checking_all_agents_reports_each_configured_entry_tagged_with_its_agent() {
    let world = World::ready()
        .claude_ready()
        .with_agent(Agent::Codex)
        .with_version("codex", "codex-cli 0.166.0")
        .with_policy(BOTH_POLICY);
    let report = world.report(None);
    assert!(report.ok, "{}", render(&report));
    assert_eq!(report.model_routing[0].id, "policy");
    assert!(
        report.model_routing[0]
            .message
            .contains("configures claude, codex")
    );
    assert_eq!(report.model_routing[0].agent, None);
    let claude: Vec<_> = tagged(&report, "claude").iter().map(|c| c.id).collect();
    assert_eq!(claude, ["host", "model", "effort", "overrides"]);
    // Codex has its own checks, which skip what Jidoka cannot judge.
    let codex = tagged(&report, "codex");
    assert_eq!(codex.len(), 4);
    assert!(
        codex
            .iter()
            .any(|c| c.id == "model" && c.status == Status::Skipped)
    );
    let text = render(&report);
    assert!(text.contains("pass     host [claude]:"), "{text}");
    assert!(text.contains("skipped  model [codex]:"), "{text}");
    let json = serde_json::to_value(&report).unwrap();
    assert!(
        json["model_routing"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["agent"] == "codex")
    );
}

// --- model routing -----------------------------------------------------------------------------

const CLAUDE_POLICY: &str = r#"{"agents":{"claude":{"stages":{
    "build":{"model":"sonnet","effort":"medium"},
    "check":{"model":"opus","effort":"high"}}}}}"#;

impl World {
    /// Writes the user's model-routing policy where doctor looks for it, inside the fake home.
    fn with_policy(mut self, policy: &str) -> Self {
        let config = self.home.path().join("config");
        fs::create_dir_all(config.join("jidoka")).unwrap();
        fs::write(config.join("jidoka").join("model-routing.json"), policy).unwrap();
        for name in ["XDG_CONFIG_HOME", "APPDATA"] {
            self.vars.insert(name.into(), config.clone().into());
        }
        self
    }

    /// Points the configuration folder at a temporary one inside the fake home, with no policy in it.
    fn with_config_folder(mut self) -> Self {
        let config = self.home.path().join("config");
        for name in ["XDG_CONFIG_HOME", "APPDATA"] {
            self.vars.insert(name.into(), config.clone().into());
        }
        self
    }

    fn with_version(mut self, agent: &str, output: &str) -> Self {
        self.versions.insert(agent.into(), output.into());
        self
    }

    fn with_var(mut self, name: &str, value: &str) -> Self {
        self.vars.insert(name.into(), value.into());
        self
    }

    fn claude_ready(self) -> Self {
        self.with_agent(Agent::Claude)
            .with_version("claude", "2.1.318 (Claude Code)")
    }
}

fn routing_check<'a>(report: &'a Report, id: &str) -> &'a Check {
    report
        .model_routing
        .iter()
        .find(|check| check.id == id)
        .unwrap_or_else(|| panic!("no {id} model-routing check in {report:?}"))
}

#[test]
fn without_a_policy_there_is_no_model_routing_section() {
    let report = World::ready().claude_ready().report(None);
    assert!(report.model_routing.is_empty());
    let json = serde_json::to_value(&report).unwrap();
    assert!(json.get("model_routing").is_none());
    assert!(!render(&report).contains("Model routing"));
}

#[test]
fn a_claude_policy_that_fits_passes_every_check() {
    let report = World::ready()
        .claude_ready()
        .with_policy(CLAUDE_POLICY)
        .report(None);
    assert!(report.ok, "{}", render(&report));
    let ids: Vec<_> = report.model_routing.iter().map(|c| c.id).collect();
    assert_eq!(ids, ["policy", "host", "model", "effort", "overrides"]);
    assert!(
        report.model_routing.iter().all(Check::passed),
        "{}",
        render(&report)
    );
}

#[test]
fn models_the_agent_tool_does_not_accept_are_named_per_stage() {
    let policy = r#"{"agents":{"claude":{"stages":{
        "check":{"model":"claude-opus-5-5","effort":"high"},"build":{"model":"sonnet","effort":"low"}}}}}"#;
    let report = World::ready()
        .claude_ready()
        .with_policy(policy)
        .report(None);
    let model = routing_check(&report, "model");
    assert_eq!(model.status, Status::Warning);
    assert!(
        model.message.contains("check: claude-opus-5-5"),
        "{}",
        model.message
    );
    assert!(!model.message.contains("build"), "{}", model.message);
    // The effort is fine, so it is reported separately.
    assert_eq!(routing_check(&report, "effort").status, Status::Pass);
    assert!(report.ok);
}

#[test]
fn variables_that_override_the_policy_are_found_wherever_they_are_set() {
    let ready = || World::ready().claude_ready().with_policy(CLAUDE_POLICY);
    let overrides = |world: &World| routing_check(&world.report(None), "overrides").status;

    // In the environment.
    let forced = ready()
        .with_var("CLAUDE_CODE_SUBAGENT_MODEL_FORCE", "1")
        .with_var("CLAUDE_CODE_SUBAGENT_MODEL", "haiku");
    let report = forced.report(None);
    let check = routing_check(&report, "overrides");
    assert_eq!(check.status, Status::Warning);
    assert!(
        check.message.contains("every subagent on haiku"),
        "{}",
        check.message
    );
    assert!(report.ok);

    let effort = ready().with_var("CLAUDE_CODE_EFFORT_LEVEL", "low");
    let report = effort.report(None);
    assert!(
        routing_check(&report, "overrides")
            .message
            .contains("CLAUDE_CODE_EFFORT_LEVEL=low (the environment)")
    );

    // Neither variable alone on the model side overrides the Agent tool's own choice.
    assert_eq!(
        overrides(&ready().with_var("CLAUDE_CODE_SUBAGENT_MODEL", "haiku")),
        Status::Pass
    );
    assert_eq!(
        overrides(&ready().with_var("CLAUDE_CODE_SUBAGENT_MODEL_FORCE", "1")),
        Status::Pass
    );
    assert_eq!(
        overrides(
            &ready()
                .with_var("CLAUDE_CODE_SUBAGENT_MODEL_FORCE", "0")
                .with_var("CLAUDE_CODE_SUBAGENT_MODEL", "haiku")
        ),
        Status::Pass
    );

    // In Claude Code's user settings and the project's settings files.
    let world = ready();
    let claude_dir = world.home.path().join(".claude");
    fs::create_dir_all(&claude_dir).unwrap();
    fs::write(
        claude_dir.join("settings.json"),
        r#"{"env":{"CLAUDE_CODE_EFFORT_LEVEL":"max"}}"#,
    )
    .unwrap();
    let report = world.report(None);
    assert!(
        routing_check(&report, "overrides")
            .message
            .contains("(user settings)")
    );

    let world = ready();
    let project_dir = world.project.path().join(".claude");
    fs::create_dir_all(&project_dir).unwrap();
    fs::write(
        project_dir.join("settings.local.json"),
        r#"{"env":{"CLAUDE_CODE_SUBAGENT_MODEL_FORCE":"1","CLAUDE_CODE_SUBAGENT_MODEL":"sonnet"}}"#,
    )
    .unwrap();
    let report = world.report(None);
    assert!(
        routing_check(&report, "overrides")
            .message
            .contains("(local project settings)")
    );
}

#[test]
fn a_codex_policy_reports_what_it_can_and_skips_the_rest() {
    let policy =
        r#"{"agents":{"codex":{"stages":{"build":{"model":"gpt-6.1-sol","effort":"medium"}}}}}"#;
    let report = World::ready()
        .with_agent(Agent::Codex)
        .with_version("codex", "codex-cli 0.99.1")
        .with_policy(policy)
        .report(None);
    assert!(report.ok, "{}", render(&report));
    let host = routing_check(&report, "host");
    assert_eq!(host.status, Status::Skipped);
    assert!(host.message.contains("0.99.1"), "{}", host.message);
    assert_eq!(routing_check(&report, "model").status, Status::Skipped);
    assert_eq!(routing_check(&report, "overrides").status, Status::Pass);
    assert!(
        report
            .model_routing
            .iter()
            .all(|c| c.status != Status::Fail)
    );

    let missing = World::ready().with_policy(policy).report(None);
    assert_eq!(routing_check(&missing, "host").status, Status::Warning);
}

const CODEX_POLICY: &str = r#"{"agents":{"codex":{"stages":{
    "build":{"model":"gpt-6.2-sol","effort":"medium"},
    "check":{"model":"gpt-9","effort":"high"}}}}}"#;

const CODEX_CATALOG: &str = r#"{"models":[
    {"slug":"gpt-6.2-sol","supported_reasoning_levels":[{"effort":"low"},{"effort":"high"}]}]}"#;

fn codex_world(catalog: Option<&str>) -> World {
    let world = World::ready()
        .with_agent(Agent::Codex)
        .with_version("codex", "codex-cli 0.99.1")
        .with_policy(CODEX_POLICY);
    if let Some(catalog) = catalog {
        let dir = world.home.path().join(".codex");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("models_cache.json"), catalog).unwrap();
    }
    world
}

#[test]
fn codex_models_and_efforts_are_checked_against_the_catalog() {
    let report = codex_world(Some(CODEX_CATALOG)).report(None);
    let model = routing_check(&report, "model");
    assert_eq!(model.status, Status::Warning);
    assert!(model.message.contains("check: gpt-9"), "{}", model.message);
    assert!(!model.message.contains("build"), "{}", model.message);
    // build asks for medium, which gpt-6.2-sol does not list; check's model is unknown.
    let effort = routing_check(&report, "effort");
    assert_eq!(effort.status, Status::Warning);
    assert!(
        effort.message.contains("build: medium"),
        "{}",
        effort.message
    );
    assert!(!effort.message.contains("check"), "{}", effort.message);

    let fits = r#"{"models":[
        {"slug":"gpt-6.2-sol","supported_reasoning_levels":[{"effort":"medium"}]},
        {"slug":"gpt-9","supported_reasoning_levels":[{"effort":"high"}]}]}"#;
    let report = codex_world(Some(fits)).report(None);
    assert_eq!(routing_check(&report, "model").status, Status::Pass);
    assert_eq!(routing_check(&report, "effort").status, Status::Pass);
}

#[test]
fn codex_checks_are_skipped_without_a_readable_catalog() {
    for catalog in [None, Some("not json"), Some(r#"{"models":"x"}"#)] {
        let report = codex_world(catalog).report(None);
        for id in ["model", "effort"] {
            let check = routing_check(&report, id);
            assert_eq!(check.status, Status::Skipped);
            assert!(
                check.message.contains("models_cache.json"),
                "{}",
                check.message
            );
        }
    }
}

#[test]
fn codex_effort_is_not_judged_when_the_catalog_lists_no_levels() {
    let catalog =
        r#"{"models":[{"slug":"gpt-6.2-sol"},{"slug":"gpt-9","supported_reasoning_levels":[]}]}"#;
    let report = codex_world(Some(catalog)).report(None);
    assert_eq!(routing_check(&report, "model").status, Status::Pass);
    assert_eq!(routing_check(&report, "effort").status, Status::Pass);
}

#[test]
fn complex_choices_are_labelled_apart_from_the_stage() {
    let policy = r#"{"agents":{"codex":{
        "stages":{"build":{"model":"gpt-6.2-sol","effort":"low"}},
        "complex":{"build":{"model":"gpt-9","effort":"high"}}}}}"#;
    let world = World::ready()
        .with_agent(Agent::Codex)
        .with_version("codex", "codex-cli 0.99.1")
        .with_policy(policy);
    let dir = world.home.path().join(".codex");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("models_cache.json"), CODEX_CATALOG).unwrap();
    let report = world.report(None);
    let model = routing_check(&report, "model");
    assert!(
        model.message.contains("build (complex): gpt-9"),
        "{}",
        model.message
    );
    assert!(!model.message.contains("build: gpt"), "{}", model.message);
}

#[test]
fn the_default_codex_policy_passes_without_its_preferred_check_model() {
    let world = World::ready().with_config_folder();
    world.create_model_routing(&[Agent::Codex]).unwrap();
    let catalog = r#"{"models":[
        {"slug":"gpt-6.2-sol"},{"slug":"gpt-6.2-astra"},{"slug":"gpt-6-luna"}]}"#;
    write_file(&world.home.path().join(".codex/models_cache.json"), catalog);
    let report = world.report(None);
    let model = routing_check(&report, "model");
    assert_eq!(model.status, Status::Pass);
    assert!(
        model.message.contains("check: gpt-6.3-astra"),
        "{}",
        model.message
    );
    assert!(!model.message.contains("session"), "{}", model.message);
}

#[test]
fn a_list_with_no_listed_model_warns_apart_from_one_that_can_fall_back() {
    let policy = r#"{"agents":{"codex":{
        "stages":{
            "build":{"model":[{"model":"gpt-9","effort":"low"},{"model":"gpt-6.2-sol","effort":"low"}]},
            "check":{"model":[{"model":"gpt-7","effort":"high"},{"model":"gpt-8","effort":"high"}]}},
        "complex":{"build":{"model":"gpt-9","effort":"high"}}}}}"#;
    let world = World::ready().with_policy(policy);
    write_file(
        &world.home.path().join(".codex/models_cache.json"),
        CODEX_CATALOG,
    );
    let report = world.report(None);
    let model = routing_check(&report, "model");
    assert_eq!(model.status, Status::Warning);
    let (unusable, covered) = model.message.split_once(". Also ").expect("two groups");
    assert!(unusable.contains("check: gpt-7, gpt-8"), "{unusable}");
    assert!(unusable.contains("build (complex): gpt-9"), "{unusable}");
    assert!(covered.contains("build: gpt-9"), "{covered}");
}

fn write_file(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn a_codex_agent_that_replaces_a_built_in_one_is_a_warning() {
    type Files<'a> = &'a [(&'a str, &'a str)];
    const PINNED: &str = "name = \"default\"\nmodel = \"gpt-6-luna\"\n";
    let cases: [(&str, Files, [&str; 2]); 3] = [
        (
            "home",
            &[(".codex/agents/any-name.toml", PINNED)],
            ["model=gpt-6-luna", "any-name.toml"],
        ),
        (
            "project",
            &[(
                ".codex/agents/team/a.toml",
                "name = \"worker\"\nmodel_reasoning_effort = \"low\"\n",
            )],
            ["model_reasoning_effort=low", "a.toml"],
        ),
        (
            "project",
            &[
                (
                    ".codex/config.toml",
                    "[agents.default]\nconfig_file = \"roles/d.toml\"\n",
                ),
                (".codex/roles/d.toml", "model = \"gpt-6-luna\"\n"),
            ],
            ["agent default sets model=gpt-6-luna", "d.toml"],
        ),
    ];
    for (base, files, expected) in cases {
        let world = codex_world(None);
        let base = match base {
            "home" => world.home.path(),
            _ => world.project.path(),
        };
        for (file, text) in files {
            write_file(&base.join(file), text);
        }
        let report = world.report(None);
        assert!(report.ok, "{}", render(&report));
        let check = routing_check(&report, "overrides");
        assert_eq!(check.status, Status::Warning, "{}", check.message);
        for part in expected {
            assert!(check.message.contains(part), "{}", check.message);
        }
    }

    let elsewhere = tempfile::tempdir().unwrap();
    write_file(&elsewhere.path().join("agents/x.toml"), PINNED);
    let mut world = codex_world(None);
    world
        .vars
        .insert("CODEX_HOME".into(), elsewhere.path().into());
    let report = world.report(None);
    assert_eq!(routing_check(&report, "overrides").status, Status::Warning);
}

#[test]
fn other_codex_agents_pass_and_an_unreadable_one_is_skipped() {
    let world = codex_world(None);
    let agents = world.home.path().join(".codex/agents");
    write_file(
        &agents.join("reviewer.toml"),
        "name = \"reviewer\"\nmodel = \"gpt-6-luna\"\n",
    );
    write_file(&agents.join("default.toml"), "name = \"default\"\n");
    let report = world.report(None);
    assert_eq!(routing_check(&report, "overrides").status, Status::Pass);

    write_file(&agents.join("broken.toml"), "name = ");
    let report = world.report(None);
    assert!(report.ok, "{}", render(&report));
    let check = routing_check(&report, "overrides");
    assert_eq!(check.status, Status::Skipped);
    assert!(check.message.contains("broken.toml"), "{}", check.message);
}

const PINNED_DEFAULT: &str = "name = \"default\"\nmodel = \"gpt-6-luna\"\n";

#[test]
fn codex_folders_from_the_root_down_to_the_start_folder_are_read() {
    let cases: [(&[(&str, &str)], &str); 2] = [
        (
            &[("a/.codex/agents/nested.toml", PINNED_DEFAULT)],
            "nested.toml",
        ),
        (
            &[
                (
                    "a/b/.codex/config.toml",
                    "[agents.default]\nconfig_file = \"declared.toml\"\n",
                ),
                ("a/b/.codex/declared.toml", PINNED_DEFAULT),
            ],
            "declared.toml",
        ),
    ];
    for (files, named) in cases {
        let world = codex_world(None);
        let start = world.project.path().join("a/b");
        fs::create_dir_all(&start).unwrap();
        for (file, text) in files {
            write_file(&world.project.path().join(file), text);
        }

        let report = world.report_from(&start, None);
        let check = routing_check(&report, "overrides");
        assert_eq!(check.status, Status::Warning, "{}", check.message);
        assert!(check.message.contains(named), "{}", check.message);

        let report = world.report(None);
        assert_eq!(routing_check(&report, "overrides").status, Status::Pass);
    }
}

#[test]
fn a_codex_home_on_the_path_to_the_start_folder_is_read_once() {
    let mut world = codex_world(None);
    let start = world.project.path().join("a/b");
    fs::create_dir_all(&start).unwrap();
    let folder = world.project.path().join("a/.codex");
    write_file(&folder.join("agents/once.toml"), PINNED_DEFAULT);
    write_file(&folder.join("config.toml"), "agents = ");
    // The same folder, spelled differently than the search of the project spells it.
    world
        .vars
        .insert("CODEX_HOME".into(), start.join("../.codex").into());

    let report = world.report_from(&start, None);
    let message = &routing_check(&report, "overrides").message;
    assert_eq!(message.matches("once.toml").count(), 1, "{message}");

    fs::remove_file(folder.join("agents/once.toml")).unwrap();
    let report = world.report_from(&start, None);
    let check = routing_check(&report, "overrides");
    assert_eq!(check.status, Status::Skipped);
    assert_eq!(
        check.message.matches("config.toml").count(),
        1,
        "{}",
        check.message
    );
}

#[test]
fn codex_folders_of_a_linked_worktree_are_read() {
    let world = codex_world(None);
    let dir = world.project.path();
    git(dir, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let elsewhere = tempfile::tempdir().unwrap();
    let worktree = elsewhere.path().join("linked");
    git(dir, &["worktree", "add", "-q", worktree.to_str().unwrap()]);
    write_file(&worktree.join(".codex/agents/linked.toml"), PINNED_DEFAULT);
    let start = worktree.join("sub");
    fs::create_dir_all(&start).unwrap();

    let report = world.report_from(&start, None);
    let message = &routing_check(&report, "overrides").message;
    assert!(message.contains("linked.toml"), "{message}");
}

// Unix only: creating a symbolic link on Windows needs a privilege that test machines may not have.
#[cfg(unix)]
#[test]
fn codex_folders_are_found_from_a_start_folder_reached_through_a_symbolic_link() {
    let world = codex_world(None);
    let project = world.project.path();
    fs::create_dir_all(project.join("a/b")).unwrap();
    write_file(&project.join("a/.codex/agents/nested.toml"), PINNED_DEFAULT);
    let elsewhere = tempfile::tempdir().unwrap();
    let link = elsewhere.path().join("link");
    std::os::unix::fs::symlink(project, &link).unwrap();

    let report = world.report_from(&link.join("a/b"), None);
    let message = &routing_check(&report, "overrides").message;
    assert!(message.contains("nested.toml"), "{message}");
}

#[test]
fn outside_a_work_tree_the_codex_folder_of_the_current_folder_is_read() {
    let world = codex_world(None);
    let folder = tempfile::tempdir().unwrap();
    write_file(
        &folder.path().join(".codex/agents/loose.toml"),
        PINNED_DEFAULT,
    );

    let report = world.report_from(folder.path(), None);
    let message = &routing_check(&report, "overrides").message;
    assert!(message.contains("loose.toml"), "{message}");
}

#[test]
fn only_a_required_copilot_model_policy_is_a_warning() {
    let policy = r#"{"agents":{"copilot":{"stages":{"build":{"model":"claude-sonnet-5.5","effort":"high"}}}}}"#;
    let world = World::ready()
        .with_agent(Agent::Copilot)
        .with_version("copilot", "GitHub Copilot CLI 1.0.0")
        .with_policy(policy);
    let file = world.project.path().join(".github/copilot/settings.json");
    write_file(
        &file,
        "// comment\n{\"subagents\":{\"agents\":{\"explore\":{\"model\":\"gpt-5\",\"effortLevel\":\"low\"}}}}",
    );
    let report = world.report(None);
    assert_eq!(routing_check(&report, "overrides").status, Status::Pass);

    write_file(
        &file,
        r#"{"subagents":{"agents":{"explore":{"model":"gpt-5","modelPolicy":"required"}}}}"#,
    );
    let report = world.report(None);
    assert!(report.ok, "{}", render(&report));
    let check = routing_check(&report, "overrides");
    assert_eq!(check.status, Status::Warning);
    assert!(
        check
            .message
            .contains("subagents.agents.explore.modelPolicy=required")
            && check.message.contains("settings.json"),
        "{}",
        check.message
    );
}

#[test]
fn a_copilot_entry_checks_the_command_models_and_effort_and_warns_about_problems() {
    let policy = r#"{"agents":{"copilot":{"stages":{
        "check":{"model":"claude-opus-4.8","effort":"high"}}}}}"#;
    let report = World::ready()
        .claude_ready()
        .with_agent(Agent::Copilot)
        .with_policy(policy)
        .report(Some(Agent::Copilot));
    let copilot = tagged(&report, "copilot");
    let ids: Vec<_> = copilot.iter().map(|c| c.id).collect();
    assert_eq!(ids, ["host", "model", "effort", "overrides"]);
    assert!(
        copilot
            .iter()
            .any(|c| c.id == "model" && c.status == Status::Pass)
    );
    assert!(copilot.iter().all(|c| !c.blocks()));
    // A missing effort is a warning, never a failure.
    let weak = r#"{"agents":{"copilot":{"stages":{
        "check":{"model":"claude-opus-4.8"},"build":{"model":"claude-sonnet-5.5","effort":"low"}}}}}"#;
    let report = World::ready()
        .claude_ready()
        .with_agent(Agent::Copilot)
        .with_policy(weak)
        .report(Some(Agent::Copilot));
    assert!(report.ok, "{}", render(&report));
    let warned: Vec<_> = tagged(&report, "copilot")
        .iter()
        .filter(|c| c.status == Status::Warning)
        .map(|c| c.id)
        .collect();
    assert_eq!(warned, ["effort"]);
    // A policy that is switched off says nothing.
    let off = World::ready()
        .claude_ready()
        .with_policy(r#"{"enabled":false,"agent":"claude"}"#)
        .report(None);
    assert!(off.model_routing.is_empty());
}

#[test]
fn a_policy_file_that_stops_run_start_makes_the_report_not_ready() {
    let policy = r#"{"agents":{"claude":{"stages":{"check":{"model":"a b"}}}}}"#;
    let report = World::ready()
        .claude_ready()
        .with_policy(policy)
        .report(None);
    assert!(!report.ok);
    assert_eq!(report.model_routing.len(), 1);
    let check = routing_check(&report, "policy");
    assert_eq!(check.status, Status::Fail);
    assert!(check.message.contains("model-routing.json") && check.message.contains("Model"));
    assert!(check.fix.as_deref().unwrap().contains("enabled"));
}

#[test]
fn a_stage_without_a_model_is_a_policy_failure() {
    let policy = r#"{"agents":{"claude":{"stages":{"build":{"effort":"low"}}}}}"#;
    let report = World::ready()
        .claude_ready()
        .with_policy(policy)
        .report(None);
    assert!(!report.ok);
    let check = routing_check(&report, "policy");
    assert_eq!(check.status, Status::Fail);
    assert!(check.message.contains("model"), "{}", check.message);
}

fn provider_check<'a>(report: &'a Report, id: &str) -> Option<&'a Check> {
    report.provider.iter().find(|check| check.id == id)
}

/// A fake host tool on PATH: a shell script that exits 0 only for the listed argument lines. Tests that
/// use it run on Unix only, because the fake is a `#!/bin/sh` script.
#[cfg(unix)]
fn fake_tool(bin: &Path, name: &str, succeeds_for: &[&str]) {
    use std::os::unix::fs::PermissionsExt;
    let cases: String = succeeds_for
        .iter()
        .map(|args| format!("  \"{args}\") exit 0 ;;\n"))
        .collect();
    let file = bin.join(name);
    fs::write(
        &file,
        format!("#!/bin/sh\ncase \"$*\" in\n{cases}esac\necho secret-output\nexit 1\n"),
    )
    .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
}

fn with_origin(world: World, url: &str) -> World {
    git(world.project.path(), &["remote", "set-url", "origin", url]);
    world
}

#[test]
fn a_github_origin_without_gh_is_a_warning_that_keeps_the_project_ready() {
    let world = with_origin(
        World::ready().claude_ready(),
        "https://github.com/me/repo.git",
    );
    let report = world.report(None);
    assert!(report.ok, "{}", render(&report));
    assert_eq!(
        provider_check(&report, "host").unwrap().status,
        Status::Pass
    );
    assert!(
        provider_check(&report, "host")
            .unwrap()
            .message
            .contains("GitHub")
    );
    assert_eq!(
        provider_check(&report, "gh").unwrap().status,
        Status::Warning
    );
    assert!(provider_check(&report, "sign-in").is_none());
    assert!(render(&report).contains("\nProvider\n"));
}

#[cfg(unix)]
#[test]
fn a_github_origin_reports_gh_and_its_sign_in() {
    let world = with_origin(World::ready(), "git@github.com:me/repo.git");
    fake_tool(world.bin.path(), "gh", &["auth status"]);
    let report = world.report(None);
    assert_eq!(provider_check(&report, "gh").unwrap().status, Status::Pass);
    assert_eq!(
        provider_check(&report, "sign-in").unwrap().status,
        Status::Pass
    );
    let not_verified = provider_check(&report, "not-verified").unwrap();
    assert_eq!(not_verified.status, Status::Skipped);
    assert!(not_verified.message.contains("token is valid"));
    assert!(not_verified.message.contains("branch policies"));

    let signed_out = with_origin(World::ready(), "git@github.com:me/repo.git");
    fake_tool(signed_out.bin.path(), "gh", &[]);
    let report = signed_out.report(None);
    let sign_in = provider_check(&report, "sign-in").unwrap();
    assert_eq!(sign_in.status, Status::Warning);
    assert!(sign_in.fix.as_deref().unwrap().contains("gh auth login"));
}

#[cfg(unix)]
const AZURE_ORIGIN: &str = "https://me@dev.azure.com/org/My%20Project/_git/repo";

#[cfg(unix)]
#[test]
fn an_azure_origin_reports_the_extension_and_the_sign_in() {
    let no_extension = with_origin(World::ready(), AZURE_ORIGIN);
    fake_tool(no_extension.bin.path(), "az", &["account show"]);
    let report = no_extension.report(None);
    assert_eq!(provider_check(&report, "az").unwrap().status, Status::Pass);
    let extension = provider_check(&report, "azure-devops-extension").unwrap();
    assert_eq!(extension.status, Status::Warning);
    assert!(
        extension
            .fix
            .as_deref()
            .unwrap()
            .contains("az extension add --name azure-devops")
    );
    // The sign-in needs no extension, so it is still reported.
    assert_eq!(
        provider_check(&report, "sign-in").unwrap().status,
        Status::Pass
    );

    let signed_out = with_origin(World::ready(), AZURE_ORIGIN);
    fake_tool(
        signed_out.bin.path(),
        "az",
        &["extension show --name azure-devops"],
    );
    let report = signed_out.report(None);
    assert_eq!(
        provider_check(&report, "azure-devops-extension")
            .unwrap()
            .status,
        Status::Pass
    );
    let sign_in = provider_check(&report, "sign-in").unwrap();
    assert_eq!(sign_in.status, Status::Warning);
    assert!(sign_in.message.contains("AZURE_DEVOPS_EXT_PAT is not set"));

    let signed_in = with_origin(World::ready(), AZURE_ORIGIN);
    fake_tool(
        signed_in.bin.path(),
        "az",
        &["extension show --name azure-devops", "account show"],
    );
    let report = signed_in.report(None);
    assert_eq!(
        provider_check(&report, "sign-in").unwrap().status,
        Status::Pass
    );
    assert!(!render(&report).contains("secret-output"));
}

#[cfg(unix)]
#[test]
fn a_personal_access_token_counts_as_signed_in_and_is_never_shown() {
    let mut world = with_origin(World::ready(), AZURE_ORIGIN);
    world
        .vars
        .insert("AZURE_DEVOPS_EXT_PAT".into(), "tok3n-value".into());
    fake_tool(
        world.bin.path(),
        "az",
        &["extension show --name azure-devops"],
    );
    let report = world.report(None);
    let sign_in = provider_check(&report, "sign-in").unwrap();
    assert_eq!(sign_in.status, Status::Pass);
    assert_eq!(sign_in.message, "AZURE_DEVOPS_EXT_PAT is set");
    assert!(!render(&report).contains("tok3n-value"));
    assert!(
        !serde_json::to_string(&report)
            .unwrap()
            .contains("tok3n-value")
    );
}

const FORGEJO_ORIGIN: &str = "git@codeberg.org:me/repo.git";

#[test]
fn a_forgejo_origin_without_fj_links_the_install_guide() {
    let world = with_origin(World::ready(), FORGEJO_ORIGIN);
    let report = world.report(None);
    let host = provider_check(&report, "host").unwrap();
    assert_eq!(host.status, Status::Pass);
    assert!(
        host.message.contains("Forgejo (codeberg.org/me/repo)"),
        "{}",
        host.message
    );
    let fj = provider_check(&report, "fj").unwrap();
    assert_eq!(fj.status, Status::Warning);
    assert!(
        fj.fix
            .as_deref()
            .unwrap()
            .contains("https://codeberg.org/forgejo-contrib/forgejo-cli#installation")
    );
    assert!(provider_check(&report, "sign-in").is_none());
}

#[cfg(unix)]
#[test]
fn a_forgejo_origin_reports_whether_fj_is_signed_in_to_the_server() {
    let signed_in = with_origin(World::ready(), FORGEJO_ORIGIN);
    fake_tool(signed_in.bin.path(), "fj", &["--host=codeberg.org whoami"]);
    let report = signed_in.report(None);
    assert_eq!(provider_check(&report, "fj").unwrap().status, Status::Pass);
    assert_eq!(
        provider_check(&report, "sign-in").unwrap().status,
        Status::Pass
    );
    assert!(!render(&report).contains("secret-output"));

    let signed_out = with_origin(World::ready(), FORGEJO_ORIGIN);
    fake_tool(signed_out.bin.path(), "fj", &[]);
    let report = signed_out.report(None);
    let sign_in = provider_check(&report, "sign-in").unwrap();
    assert_eq!(sign_in.status, Status::Warning);
    assert_eq!(
        sign_in.fix.as_deref(),
        Some(
            "Run `fj -H codeberg.org auth login`; if fj does not support `login` for this server, create an access token under Settings → Applications on the server and run `fj -H codeberg.org auth add-key <username>`."
        )
    );
}
