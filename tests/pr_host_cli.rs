//! `jidoka pr host` in a real git repository.
#![allow(
    clippy::unwrap_used,
    reason = "integration test helpers fail the test by panicking"
)]

mod common;

use std::process::Command;

fn git(dir: &std::path::Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "{args:?}");
}

#[test]
fn prints_the_github_enterprise_cloud_host_as_json_and_fails_for_an_unknown_one() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "--quiet"]);
    git(
        repo.path(),
        &[
            "remote",
            "add",
            "origin",
            "https://acme.ghe.com/acme/app.git",
        ],
    );
    let output = common::jidoka_in(home.path())
        .current_dir(repo.path())
        .args(["pr", "host", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["provider"], "github");
    assert_eq!(json["host"], "acme.ghe.com");
    assert_eq!(json["owner"], "acme");
    assert_eq!(json["repository"], "app");

    git(
        repo.path(),
        &[
            "remote",
            "set-url",
            "origin",
            "https://git.example.org/acme/app",
        ],
    );
    let output = common::jidoka_in(home.path())
        .current_dir(repo.path())
        .args(["pr", "host"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("jidoka.prProvider github"));
}
