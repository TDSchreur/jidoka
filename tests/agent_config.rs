//! The repository's own agent configuration must stay the same for Claude, Codex and Copilot.
//! See `docs/adr/0033-project-agent-configuration-lives-in-mirrored-folders.md`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration test helpers fail the test by panicking"
)]

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

/// Workflow skills that `build.rs` bundles from `.agents/skills`. Claude gets them through
/// `jidoka install`, so they have no copy in `.claude/skills`.
const BUNDLED_WORKFLOW_SKILLS: [&str; 6] = [
    "jidoka",
    "jidoka-full",
    "jidoka-fast",
    "jidoka-balanced",
    "jidoka-procedures",
    "jidoka-triage",
];

/// The dev-only skill that `.claude/skills` holds as a thin pointer instead of a copy.
const POINTER_SKILL: &str = "rust";

fn repo_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
}

/// Reads a file with `\r\n` turned into `\n`, because git may check files out with CRLF on Windows.
fn read(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
        .replace("\r\n", "\n")
}

fn subfolder_names(folder: &Path) -> BTreeSet<String> {
    fs::read_dir(folder)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", folder.display()))
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

/// Lists every file under `root` as a path relative to it, with `/` separators.
fn files_under(root: &Path, skip_top_level: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let relative: Vec<_> = path
                .strip_prefix(root)
                .unwrap()
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            if relative[0] != skip_top_level {
                found.insert(relative.join("/"));
            }
        }
    }
    found
}

/// Returns the text between the opening and closing `---` lines, and the text after them.
fn split_frontmatter(markdown: &str, path: &Path) -> (String, String) {
    let rest = markdown.strip_prefix("---\n").unwrap_or_else(|| {
        panic!(
            "{} must start with a `---` frontmatter block",
            path.display()
        )
    });
    let (frontmatter, body) = rest
        .split_once("\n---\n")
        .unwrap_or_else(|| panic!("{} has no closing `---` line", path.display()));
    (frontmatter.to_string(), body.to_string())
}

/// Returns the value of a single-line `key: value` entry in a frontmatter block.
fn frontmatter_value(frontmatter: &str, key: &str, path: &Path) -> String {
    let prefix = format!("{key}: ");
    frontmatter
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("{} has no `{key}:` line in its frontmatter", path.display()))
        .to_string()
}

/// Lists every `SKILL.md` and reviewer agent `.md` file whose frontmatter agents must parse.
fn frontmatter_files() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in ["skills", ".agents/skills", ".claude/skills"] {
        let root = repo_path(root);
        for name in subfolder_names(&root) {
            let skill = root.join(name).join("SKILL.md");
            if skill.is_file() {
                found.push(skill);
            }
        }
    }
    for entry in fs::read_dir(repo_path(".claude/agents")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "md") {
            found.push(path);
        }
    }
    found
}

const MAX_DESCRIPTION_CHARS: usize = 1024;

/// Agents such as Copilot CLI refuse a skill whose frontmatter is not valid YAML, for example a
/// plain `description:` that contains `: `. Quote such values. Copilot CLI also refuses a
/// description of more than 1024 characters.
#[test]
fn frontmatter_is_valid_yaml_with_name_and_description() {
    let files = frontmatter_files();
    assert!(!files.is_empty(), "expected skill and agent files");
    for path in files {
        let (frontmatter, _) = split_frontmatter(&read(&path), &path);
        let parsed: serde_yaml_ng::Value = serde_yaml_ng::from_str(&frontmatter).unwrap_or_else(
            |error| {
                panic!(
                    "the frontmatter of {} is not valid YAML ({error}); quote the value with the colon",
                    path.display()
                )
            },
        );
        for key in ["name", "description"] {
            assert!(
                parsed.get(key).is_some_and(serde_yaml_ng::Value::is_string),
                "the frontmatter of {} needs a text `{key}`",
                path.display()
            );
        }
        let length = parsed["description"]
            .as_str()
            .map_or(0, |text| text.chars().count());
        assert!(
            length <= MAX_DESCRIPTION_CHARS,
            "the description of {} has {length} characters; Copilot CLI refuses more than {MAX_DESCRIPTION_CHARS}",
            path.display()
        );
    }
}

#[test]
fn skills_in_both_folders_are_copies() {
    let agents = repo_path(".agents/skills");
    let claude = repo_path(".claude/skills");
    let shared: Vec<String> = subfolder_names(&agents)
        .intersection(&subfolder_names(&claude))
        .cloned()
        .collect();
    assert!(
        !shared.is_empty(),
        "expected skills present in both folders"
    );

    for name in shared {
        let canonical = agents.join(&name);
        let copy = claude.join(&name);
        if name == POINTER_SKILL {
            let pointer_files = files_under(&copy, "");
            assert_eq!(
                pointer_files,
                BTreeSet::from(["SKILL.md".to_string()]),
                ".claude/skills/{name} must contain only SKILL.md (a pointer); remove the other files"
            );
            let canonical_skill = canonical.join("SKILL.md");
            let copy_skill = copy.join("SKILL.md");
            let (canonical_front, _) = split_frontmatter(&read(&canonical_skill), &canonical_skill);
            let (copy_front, _) = split_frontmatter(&read(&copy_skill), &copy_skill);
            assert_eq!(
                copy_front, canonical_front,
                "the frontmatter of .claude/skills/{name}/SKILL.md must equal that of .agents/skills/{name}/SKILL.md; copy it over"
            );
            continue;
        }

        // `agents/` holds Codex-only metadata that Claude does not need.
        let canonical_files = files_under(&canonical, "agents");
        let copy_files = files_under(&copy, "");
        assert_eq!(
            copy_files, canonical_files,
            "the files of .claude/skills/{name} and .agents/skills/{name} differ (ignoring agents/); make .claude/skills/{name} a copy of .agents/skills/{name}"
        );
        for file in canonical_files {
            assert_eq!(
                read(&copy.join(&file)),
                read(&canonical.join(&file)),
                ".claude/skills/{name}/{file} differs from .agents/skills/{name}/{file}; copy the .agents version over it"
            );
        }
    }
}

#[test]
fn every_dev_skill_exists_for_claude_and_codex() {
    let agents = subfolder_names(&repo_path(".agents/skills"));
    let claude = subfolder_names(&repo_path(".claude/skills"));
    let bundled: BTreeSet<String> = BUNDLED_WORKFLOW_SKILLS
        .iter()
        .map(ToString::to_string)
        .collect();

    let missing_for_claude: Vec<_> = agents.difference(&claude).cloned().collect();
    let unexpected_missing: Vec<_> = missing_for_claude
        .iter()
        .filter(|name| !bundled.contains(*name))
        .collect();
    assert!(
        unexpected_missing.is_empty(),
        "skills in .agents/skills without a copy in .claude/skills: {unexpected_missing:?}; copy each folder (or add it to BUNDLED_WORKFLOW_SKILLS if build.rs bundles it)"
    );

    let missing_for_codex: Vec<_> = claude.difference(&agents).collect();
    assert!(
        missing_for_codex.is_empty(),
        "skills in .claude/skills without a folder in .agents/skills: {missing_for_codex:?}; add the canonical skill to .agents/skills"
    );
}

#[test]
fn reviewer_agents_match_for_claude_and_codex() {
    let claude_agents = repo_path(".claude/agents");
    let codex_agents = repo_path(".codex/agents");
    let names = |folder: &Path, extension: &str| -> BTreeSet<String> {
        fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|found| found == extension))
            .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
            .collect()
    };
    let markdown_names = names(&claude_agents, "md");
    assert_eq!(
        markdown_names,
        names(&codex_agents, "toml"),
        "every .claude/agents/<name>.md needs a .codex/agents/<name>.toml and the reverse"
    );
    assert!(!markdown_names.is_empty(), "expected reviewer agents");

    for name in markdown_names {
        let markdown_path = claude_agents.join(format!("{name}.md"));
        let toml_path = codex_agents.join(format!("{name}.toml"));
        let (frontmatter, body) = split_frontmatter(&read(&markdown_path), &markdown_path);
        let codex: toml::Table = read(&toml_path)
            .parse()
            .unwrap_or_else(|error| panic!("{} is not valid TOML: {error}", toml_path.display()));
        let codex_text = |key: &str| {
            codex
                .get(key)
                .and_then(toml::Value::as_str)
                .unwrap_or_else(|| panic!("{} has no string `{key}`", toml_path.display()))
        };

        for key in ["name", "description"] {
            assert_eq!(
                codex_text(key),
                frontmatter_value(&frontmatter, key, &markdown_path),
                "`{key}` differs between .claude/agents/{name}.md and .codex/agents/{name}.toml; make them equal"
            );
        }
        assert_eq!(
            codex_text("developer_instructions").trim(),
            body.trim(),
            "developer_instructions in .codex/agents/{name}.toml must equal the body of .claude/agents/{name}.md; copy the body over"
        );
    }
}

#[test]
fn every_instruction_is_listed_in_agents_md_scoped_guides() {
    let agents_md = read(&repo_path("AGENTS.md"));
    let section = agents_md
        .split_once("## Scoped guides")
        .expect("AGENTS.md must have a `## Scoped guides` section")
        .1
        .split("\n## ")
        .next()
        .unwrap();

    let instructions = repo_path(".github/instructions");
    for entry in fs::read_dir(&instructions).unwrap() {
        let file = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            section.contains(&format!("(.github/instructions/{file})")),
            "AGENTS.md `## Scoped guides` must link .github/instructions/{file}; add a line for it"
        );
    }
}

/// Every hook command of a configuration file as (event, command).
fn registered_hooks(file: &str) -> BTreeSet<(String, String)> {
    let config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(repo_path(file)).unwrap()).unwrap();
    let mut found = BTreeSet::new();
    for (event, groups) in config["hooks"].as_object().unwrap() {
        for group in groups.as_array().unwrap() {
            for hook in group["hooks"].as_array().unwrap() {
                found.insert((event.clone(), hook["command"].as_str().unwrap().to_string()));
            }
        }
    }
    found
}

#[test]
fn codex_and_claude_register_the_same_hook_scripts() {
    let claude = registered_hooks(".claude/settings.json");
    assert_eq!(
        claude,
        registered_hooks(".codex/hooks.json"),
        "the two configurations register different hooks"
    );
    for (_, command) in &claude {
        assert!(
            command.starts_with("bash \"$(git rev-parse --show-toplevel)/.claude/hooks/")
                && command.ends_with(".sh\"; exit $LASTEXITCODE"),
            "{command}"
        );
    }

    let codex: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(repo_path(".codex/hooks.json")).unwrap()).unwrap();
    for event in ["PreToolUse", "PostToolUse"] {
        for group in codex["hooks"][event].as_array().unwrap() {
            assert!(
                group["matcher"].as_str().unwrap().contains("apply_patch"),
                "{event} matcher does not cover apply_patch: {group}"
            );
        }
    }

    for (command, windows) in codex_hook_commands(&codex) {
        let script = command
            .split('/')
            .next_back()
            .unwrap()
            .trim_end_matches("\"; exit $LASTEXITCODE");
        assert_eq!(
            windows,
            format!(
                "bash -c \"exec bash \\\"$(git rev-parse --show-toplevel)/.claude/hooks/{script}\\\"\""
            ),
            "commandWindows differs from {command}"
        );
    }
}

/// Each Codex hook's `command` with its `commandWindows`; a missing field fails the test.
fn codex_hook_commands(codex: &serde_json::Value) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for groups in codex["hooks"].as_object().unwrap().values() {
        for group in groups.as_array().unwrap() {
            for hook in group["hooks"].as_array().unwrap() {
                let command = hook["command"].as_str().unwrap().to_string();
                let windows = hook["commandWindows"]
                    .as_str()
                    .unwrap_or_else(|| panic!("no commandWindows for {command}"))
                    .to_string();
                found.push((command, windows));
            }
        }
    }
    found
}

#[test]
fn codex_and_claude_configure_the_same_mcp_servers() {
    let claude: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(repo_path(".mcp.json")).unwrap()).unwrap();
    let codex: toml::Table = fs::read_to_string(repo_path(".codex/config.toml"))
        .unwrap()
        .parse()
        .unwrap();
    let claude_names: BTreeSet<&str> = claude["mcpServers"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let codex_names: BTreeSet<&str> = codex["mcp_servers"]
        .as_table()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(claude_names, codex_names);
}
