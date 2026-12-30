//! Behavior of `scripts/try-local.sh`, run against a fake `cargo` that leaves the test binary in place.
#![cfg_attr(
    unix,
    allow(
        clippy::unwrap_used,
        reason = "integration test helpers fail the test by panicking"
    )
)]
#![cfg(unix)]

#[expect(dead_code, reason = "this test uses only part of the shared helpers")]
mod common;

use std::{
    env, fs,
    os::unix::fs::{PermissionsExt, symlink},
    process::{Command, Output},
};

const SCRIPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/try-local.sh");

#[test]
fn runs_the_command_against_a_throwaway_dashboard_and_passes_its_status_on() {
    let root = tempfile::tempdir().unwrap();
    let [home, bin, target, temp] = ["home", "bin", "target", "temp"].map(|name| {
        let path = root.path().join(name);
        fs::create_dir(&path).unwrap();
        path
    });
    let cargo = bin.join("cargo");
    fs::write(&cargo, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
    fs::create_dir(target.join("debug")).unwrap();
    symlink(env!("CARGO_BIN_EXE_jidoka"), target.join("debug/jidoka")).unwrap();
    let path = env::join_paths(
        std::iter::once(bin).chain(env::split_paths(&env::var_os("PATH").unwrap())),
    )
    .unwrap();

    let mut command = Command::new("/bin/sh");
    common::isolate(&mut command, &home);
    let output = command
        .args([SCRIPT, "sh", "-c"])
        .arg(r#"id=$(jidoka run start demo --agent claude) && jidoka run inspect "$id" && exit 7"#)
        .env("PATH", path)
        .env("CARGO_TARGET_DIR", &target)
        .env("TMPDIR", &temp)
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(7), "{}", describe(&output));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("demo"), "{}", describe(&output));
    assert_eq!(fs::read_dir(&temp).unwrap().count(), 0, "temp folder kept");
    assert_eq!(fs::read_dir(&home).unwrap().count(), 0, "real home used");
}

#[test]
fn prints_usage_without_a_command() {
    let output = Command::new("/bin/sh").arg(SCRIPT).output().unwrap();
    assert_eq!(output.status.code(), Some(2), "{}", describe(&output));
}

fn describe(output: &Output) -> String {
    format!(
        "{}\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}
