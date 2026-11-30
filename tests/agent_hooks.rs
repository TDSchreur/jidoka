//! Behavior of the hook scripts in `.claude/hooks/` for Claude, Codex and Copilot payloads, and that the
//! Claude and Codex configurations register the same scripts.
#![cfg_attr(
    unix,
    allow(
        clippy::unwrap_used,
        reason = "integration test helpers fail the test by panicking"
    )
)]
#![cfg(unix)]

use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// git in `dir` without the user's own settings and with a fixed author.
fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(dir)
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", dir.join("no-such-gitconfig"))
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

/// A repository that carries the hook scripts, plus a linked worktree of it.
struct Repo {
    _dir: TempDir,
    main: PathBuf,
    worktree: PathBuf,
}

impl Repo {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().canonicalize().unwrap().join("main");
        let worktree = dir.path().canonicalize().unwrap().join("wt");
        let hooks = main.join(".claude/hooks");
        fs::create_dir_all(&hooks).unwrap();
        for entry in fs::read_dir(Path::new(ROOT).join(".claude/hooks")).unwrap() {
            let from = entry.unwrap().path();
            fs::copy(&from, hooks.join(from.file_name().unwrap())).unwrap();
        }
        git(&main, &["init", "-q"]);
        git(&main, &["add", "."]);
        git(&main, &["commit", "-q", "-m", "init"]);
        git(
            &main,
            &["worktree", "add", "-q", worktree.to_str().unwrap()],
        );
        Self {
            _dir: dir,
            main,
            worktree,
        }
    }

    fn script(&self, name: &str) -> PathBuf {
        self.main.join(".claude/hooks").join(name)
    }
}

/// The payload forms of an edit of `file` (absolute) from the four agents, with `cwd` as the session directory.
fn edit_payloads(cwd: &Path, file: &Path) -> Vec<Value> {
    let cwd = cwd.to_str().unwrap();
    let relative = file
        .strip_prefix(cwd)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let patch =
        format!("*** Begin Patch\n*** Update File: {relative}\n@@\n-a\n+b\n*** End Patch\n");
    vec![
        json!({"hook_event_name": "PreToolUse", "cwd": cwd, "tool_name": "Edit",
            "tool_input": {"file_path": file, "old_string": "a", "new_string": "b"}}),
        json!({"hook_event_name": "PreToolUse", "cwd": cwd, "tool_name": "Edit",
            "tool_input": {"path": file, "old_str": "a", "new_str": "b"}}),
        json!({"hook_event_name": "PreToolUse", "cwd": cwd, "tool_name": "Edit",
            "tool_input": patch}),
        json!({"hook_event_name": "PreToolUse", "cwd": cwd, "tool_name": "apply_patch",
            "tool_input": {"command": patch}}),
    ]
}

/// A Codex or Copilot apply_patch payload with these patch lines.
fn patch_payload(cwd: &Path, lines: &[&str]) -> Value {
    let patch = format!("*** Begin Patch\n{}\n*** End Patch\n", lines.join("\n"));
    json!({"hook_event_name": "PreToolUse", "cwd": cwd, "tool_name": "apply_patch",
        "tool_input": {"command": patch}})
}

/// Runs `sh script` with `payload` on stdin; returns the exit code and stderr.
fn run_hook(script: &Path, payload: &Value, dir: &Path, envs: &[(&str, &str)]) -> (i32, String) {
    let mut command = Command::new("sh");
    command
        .arg(script)
        .current_dir(dir)
        .env_remove("JIDOKA_ALLOW_MAIN_EDITS")
        .env_remove("JIDOKA_ALLOW_PROTECTED_EDITS")
        .env_remove("JIDOKA_SKIP_STOP_VERIFY")
        .env_remove("CLAUDE_PROJECT_DIR")
        .envs(envs.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    (
        output.status.code().unwrap(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn require_jidoka_run_blocks_the_main_checkout_for_every_payload_form() {
    let repo = Repo::new();
    let script = repo.script("require-jidoka-run.sh");
    for (root, expected) in [(&repo.main, 2), (&repo.worktree, 0)] {
        for payload in edit_payloads(root, &root.join("src/a.rs")) {
            let (code, stderr) = run_hook(&script, &payload, root, &[]);
            assert_eq!(code, expected, "{payload}: {stderr}");
        }
    }
}

#[test]
fn require_jidoka_run_allows_the_escape_hatch_and_files_outside_a_repository() {
    let repo = Repo::new();
    let script = repo.script("require-jidoka-run.sh");
    let payload = &edit_payloads(&repo.main, &repo.main.join("a.rs"))[1];
    let (code, _) = run_hook(
        &script,
        payload,
        &repo.main,
        &[("JIDOKA_ALLOW_MAIN_EDITS", "1")],
    );
    assert_eq!(code, 0);

    let outside = tempfile::tempdir().unwrap();
    let outside = outside.path().canonicalize().unwrap();
    let payload = &edit_payloads(&outside, &outside.join("a.rs"))[1];
    assert_eq!(run_hook(&script, payload, &outside, &[]).0, 0);
}

#[test]
fn block_protected_paths_checks_every_path_of_a_patch() {
    let repo = Repo::new();
    let script = repo.script("block-protected-paths.sh");
    let cwd = &repo.worktree;
    let blocked = [
        vec!["*** Update File: src/a.rs", "*** Move to: Cargo.lock"],
        vec!["*** Add File: src/a.rs", "*** Delete File: target/debug/x"],
        vec!["*** Update File: third-party/dep/lib.rs"],
    ];
    for lines in blocked {
        let (code, stderr) = run_hook(&script, &patch_payload(cwd, &lines), cwd, &[]);
        assert_eq!(code, 2, "{lines:?}: {stderr}");
    }

    let allowed = patch_payload(
        cwd,
        &["*** Update File: src/a.rs", "*** Add File: docs/b.md"],
    );
    assert_eq!(run_hook(&script, &allowed, cwd, &[]).0, 0);
    let copilot = json!({"cwd": cwd, "tool_name": "Edit",
        "tool_input": {"path": cwd.join("Cargo.lock"), "old_str": "a", "new_str": "b"}});
    assert_eq!(run_hook(&script, &copilot, cwd, &[]).0, 2);
    assert_eq!(
        run_hook(
            &script,
            &copilot,
            cwd,
            &[("JIDOKA_ALLOW_PROTECTED_EDITS", "1")]
        )
        .0,
        0
    );
}

#[test]
fn rustfmt_formats_every_rust_file_of_a_patch() {
    let repo = Repo::new();
    let script = repo.script("rustfmt-on-edit.sh");
    let cwd = &repo.worktree;
    for name in ["a.rs", "b.rs"] {
        fs::write(cwd.join(name), "fn   main( ){ }\n").unwrap();
    }
    fs::write(cwd.join("c.txt"), "keep   this\n").unwrap();
    let payload = patch_payload(
        cwd,
        &[
            "*** Update File: a.rs",
            "*** Add File: b.rs",
            "*** Add File: c.txt",
        ],
    );
    assert_eq!(run_hook(&script, &payload, cwd, &[]).0, 0);
    for name in ["a.rs", "b.rs"] {
        assert_eq!(
            fs::read_to_string(cwd.join(name)).unwrap(),
            "fn main() {}\n"
        );
    }
    assert_eq!(
        fs::read_to_string(cwd.join("c.txt")).unwrap(),
        "keep   this\n"
    );
}

#[test]
fn verify_on_stop_exit_code_depends_on_the_agent() {
    let repo = Repo::new();
    let script = repo.script("verify-on-stop.sh");
    let cwd = &repo.worktree;
    fs::create_dir_all(cwd.join("scripts")).unwrap();
    let verify = cwd.join("scripts/verify.sh");
    fs::write(&verify, "#!/bin/sh\necho verify-failed\nexit 1\n").unwrap();
    fs::set_permissions(&verify, fs::Permissions::from_mode(0o755)).unwrap();
    fs::create_dir_all(cwd.join("src")).unwrap();
    fs::write(cwd.join("src/a.rs"), "fn main() {}\n").unwrap();

    let copilot = json!({"hook_event_name": "Stop", "cwd": cwd, "stop_reason": "end_turn",
        "stop_hook_active": false});
    let claude = json!({"hook_event_name": "Stop", "cwd": cwd, "stop_hook_active": false});
    let (code, stderr) = run_hook(&script, &copilot, &repo.main, &[]);
    assert_eq!((code, stderr.contains("verify-failed")), (2, true));
    assert_eq!(run_hook(&script, &claude, &repo.main, &[]).0, 1);

    let project = cwd.to_str().unwrap();
    let envs = [("CLAUDE_PROJECT_DIR", project)];
    assert_eq!(run_hook(&script, &claude, &repo.main, &envs).0, 1);

    let active = json!({"hook_event_name": "Stop", "cwd": cwd, "stop_reason": "end_turn",
        "stop_hook_active": true});
    assert_eq!(run_hook(&script, &active, &repo.main, &[]).0, 0);
}

/// Every hook command of a configuration file as (event, command).
fn registered(file: &str) -> BTreeSet<(String, String)> {
    let config: Value =
        serde_json::from_str(&fs::read_to_string(Path::new(ROOT).join(file)).unwrap()).unwrap();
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
    let claude = registered(".claude/settings.json");
    assert_eq!(claude, registered(".codex/hooks.json"));
    assert_eq!(claude.len(), 4);
    for (_, command) in &claude {
        assert!(
            command.starts_with("bash \"$(git rev-parse --show-toplevel)/.claude/hooks/"),
            "{command}"
        );
    }

    let codex: Value = serde_json::from_str(
        &fs::read_to_string(Path::new(ROOT).join(".codex/hooks.json")).unwrap(),
    )
    .unwrap();
    for event in ["PreToolUse", "PostToolUse"] {
        for group in codex["hooks"][event].as_array().unwrap() {
            assert!(group["matcher"].as_str().unwrap().contains("apply_patch"));
        }
    }
    assert_eq!(codex["hooks"]["Stop"][0]["hooks"][0]["timeout"], 600);
}
