//! Behavior of the hook scripts in `.claude/hooks/` for Claude, Codex and Copilot payloads, and that the
//! Claude and Codex configurations register the same scripts.
#![cfg_attr(
    unix,
    allow(
        clippy::unwrap_used,
        reason = "integration test helpers fail the test by panicking"
    )
)]
// Unix only: the tests set executable bits with std::os::unix and run the scripts with `sh`, which Windows CI does not provide.
#![cfg(unix)]

use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    io::{ErrorKind, Write},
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
    // A hook that exits before reading stdin (the escape hatch) closes the pipe.
    match child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
    {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => panic!("write stdin: {error}"),
        _ => {}
    }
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
    let (code, stderr) = run_hook(
        &script,
        payload,
        &repo.main,
        &[("JIDOKA_ALLOW_MAIN_EDITS", "1")],
    );
    assert_eq!(code, 0, "{payload}: {stderr}");

    let outside = tempfile::tempdir().unwrap();
    let outside = outside.path().canonicalize().unwrap();
    let payload = &edit_payloads(&outside, &outside.join("a.rs"))[1];
    let (code, stderr) = run_hook(&script, payload, &outside, &[]);
    assert_eq!(code, 0, "{payload}: {stderr}");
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
        let payload = patch_payload(cwd, &lines);
        let (code, stderr) = run_hook(&script, &payload, cwd, &[]);
        assert_eq!(code, 2, "{payload}: {stderr}");
    }

    // The same file named in other ways, from the repository root and from a subdirectory.
    fs::create_dir_all(cwd.join("src")).unwrap();
    let src = cwd.join("src");
    let aliases = [
        (cwd, "./Cargo.lock"),
        (cwd, "src/../Cargo.lock"),
        (&src, "../Cargo.lock"),
    ];
    for (dir, name) in aliases {
        let payload = patch_payload(dir, &[&format!("*** Update File: {name}")]);
        let (code, stderr) = run_hook(&script, &payload, dir, &[]);
        assert_eq!(code, 2, "{payload}: {stderr}");
    }

    let allowed = [
        patch_payload(
            cwd,
            &["*** Update File: src/a.rs", "*** Add File: docs/b.md"],
        ),
        // Edit content that mentions a patch header is not an edited path.
        patch_payload(
            cwd,
            &[
                "*** Update File: src/a.rs",
                "@@",
                "+*** Update File: Cargo.lock",
            ],
        ),
        json!({"cwd": cwd, "tool_name": "Edit", "tool_input": {"file_path": cwd.join("src/a.rs"),
            "old_string": "a", "new_string": "*** Update File: Cargo.lock"}}),
        json!({"cwd": cwd, "tool_name": "Edit", "tool_input": {"file_path": cwd.join("src/a.rs"),
            "old_string": "a", "new_string": "docs\n*** Update File: Cargo.lock\n"}}),
    ];
    for payload in allowed {
        let (code, stderr) = run_hook(&script, &payload, cwd, &[]);
        assert_eq!(code, 0, "{payload}: {stderr}");
    }

    let copilot = json!({"cwd": cwd, "tool_name": "Edit",
        "tool_input": {"path": cwd.join("src/../Cargo.lock"), "old_str": "a", "new_str": "b"}});
    let (code, stderr) = run_hook(&script, &copilot, cwd, &[]);
    assert_eq!(code, 2, "{copilot}: {stderr}");
    let envs = [("JIDOKA_ALLOW_PROTECTED_EDITS", "1")];
    let (code, stderr) = run_hook(&script, &copilot, cwd, &envs);
    assert_eq!(code, 0, "{copilot}: {stderr}");
}

/// Prints what `edited_paths` finds in `payload`.
fn edited_paths(payload: &Value) -> String {
    let script = Path::new(ROOT).join(".claude/hooks/hook-paths.sh");
    let output = Command::new("sh")
        .args(["-c", ". \"$0\"; edited_paths \"$1\""])
        .arg(script)
        .arg(payload.to_string())
        .output()
        .unwrap();
    assert!(output.status.success(), "{payload}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn edited_paths_reads_windows_paths() {
    // Path parsing does not depend on the OS, so Windows payloads are checked here too.
    let cwd = r"C:\Users\dev\repo";
    let edit = json!({"cwd": cwd, "tool_input": {"file_path": r"C:\Users\dev\repo\src\x.rs"}});
    assert_eq!(edited_paths(&edit), "C:/Users/dev/repo/src/x.rs\n");

    let patch = "*** Begin Patch\n*** Update File: src\\y.rs\n@@\n-a\n+b\n*** Add File: D:\\z.rs\n*** End Patch\n";
    let patch = json!({"cwd": cwd, "tool_input": {"command": patch}});
    assert_eq!(
        edited_paths(&patch),
        "C:/Users/dev/repo/src/y.rs\nD:/z.rs\n"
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
    let (code, stderr) = run_hook(&script, &payload, cwd, &[]);
    assert_eq!(code, 0, "{payload}: {stderr}");
    for name in ["a.rs", "b.rs"] {
        assert_eq!(
            fs::read_to_string(cwd.join(name)).unwrap(),
            "fn main() {}\n",
            "{name} was not formatted"
        );
    }
    assert_eq!(
        fs::read_to_string(cwd.join("c.txt")).unwrap(),
        "keep   this\n",
        "c.txt must be left alone"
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
    assert_eq!(code, 2, "{copilot}: {stderr}");
    assert!(stderr.contains("verify-failed"), "{stderr}");
    let (code, stderr) = run_hook(&script, &claude, &repo.main, &[]);
    assert_eq!(code, 1, "{claude}: {stderr}");

    let project = cwd.to_str().unwrap();
    let envs = [("CLAUDE_PROJECT_DIR", project)];
    let (code, stderr) = run_hook(&script, &claude, &repo.main, &envs);
    assert_eq!(code, 1, "{claude}: {stderr}");

    // Codex sets no CLAUDE_PROJECT_DIR, and the session can be in a subdirectory.
    let subdir =
        json!({"hook_event_name": "Stop", "cwd": cwd.join("src"), "stop_hook_active": false});
    let (code, stderr) = run_hook(&script, &subdir, &repo.main, &[]);
    assert_eq!(code, 1, "{subdir}: {stderr}");
    assert!(stderr.contains("verify-failed"), "{stderr}");

    let active = json!({"hook_event_name": "Stop", "cwd": cwd, "stop_reason": "end_turn",
        "stop_hook_active": true});
    let (code, stderr) = run_hook(&script, &active, &repo.main, &[]);
    assert_eq!(code, 0, "{active}: {stderr}");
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
    assert_eq!(
        claude,
        registered(".codex/hooks.json"),
        "the two configurations register different hooks"
    );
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
            assert!(
                group["matcher"].as_str().unwrap().contains("apply_patch"),
                "{event} matcher does not cover apply_patch: {group}"
            );
        }
    }
}
