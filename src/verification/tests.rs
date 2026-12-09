use super::*;

fn config(text: &str) -> Result<VerifyConfig, String> {
    parse_config(text, Path::new(CONFIG_FILE))
}

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_string()).collect()
}

#[test]
fn missing_file_names_the_file_and_shows_the_shape() {
    let dir = tempfile::tempdir().unwrap();
    let error = read_config(dir.path()).unwrap_err();
    assert!(
        error.contains(".jidoka/jidoka.toml does not exist"),
        "{error}"
    );
    assert!(error.contains("[verify]"), "{error}");
}

#[test]
fn file_without_a_command_is_refused() {
    for text in ["", "[verify]\nticket = [\"make\", \"quick\"]\n"] {
        let error = config(text).unwrap_err();
        assert!(error.contains("has no `[verify] command`"), "{error}");
    }
}

#[test]
fn unknown_keys_and_bad_syntax_are_invalid() {
    for (text, expected) in [
        (
            "[verify]\ncommand = [\"make\"]\ncomand = [\"make\"]\n",
            "comand",
        ),
        ("[verfy]\ncommand = [\"make\"]\n", "verfy"),
        ("[verify]\ncommand = \"make check\"\n", "is not valid"),
        ("[verify\n", "is not valid"),
    ] {
        let error = config(text).unwrap_err();
        assert!(error.contains(expected), "{text:?}: {error}");
        assert!(error.contains("Expected shape"), "{text:?}: {error}");
    }
}

#[test]
fn empty_commands_and_zero_timeout_are_refused() {
    for text in [
        "[verify]\ncommand = []\n",
        "[verify]\ncommand = [\"make\"]\nwindows-ticket = [\"\"]\n",
        "[verify]\ncommand = [\"make\"]\ntimeout-minutes = 0\n",
    ] {
        assert!(config(text).is_err(), "{text:?} was accepted");
    }
}

#[test]
fn commands_fall_back_per_platform() {
    let only_command = config("[verify]\ncommand = [\"full\"]\n").unwrap();
    for (scope, windows) in [
        (Scope::Full, false),
        (Scope::Ticket, false),
        (Scope::Full, true),
        (Scope::Ticket, true),
    ] {
        assert_eq!(only_command.command_for(scope, windows), argv(&["full"]));
    }

    let with_ticket = config("[verify]\ncommand = [\"full\"]\nticket = [\"quick\"]\n").unwrap();
    assert_eq!(with_ticket.command_for(Scope::Full, true), argv(&["full"]));
    assert_eq!(
        with_ticket.command_for(Scope::Ticket, false),
        argv(&["quick"])
    );
    assert_eq!(
        with_ticket.command_for(Scope::Ticket, true),
        argv(&["quick"])
    );

    let windows = config(
        "[verify]\ncommand = [\"full\"]\nticket = [\"quick\"]\nwindows-command = [\"win-full\"]\n",
    )
    .unwrap();
    assert_eq!(windows.command_for(Scope::Full, false), argv(&["full"]));
    assert_eq!(windows.command_for(Scope::Full, true), argv(&["win-full"]));
    assert_eq!(
        windows.command_for(Scope::Ticket, true),
        argv(&["win-full"])
    );

    let all = config(
        "[verify]\ncommand = [\"full\"]\nticket = [\"quick\"]\nwindows-command = [\"win-full\"]\n\
         windows-ticket = [\"win-quick\", \"--fast\"]\n",
    )
    .unwrap();
    assert_eq!(all.command_for(Scope::Ticket, false), argv(&["quick"]));
    assert_eq!(
        all.command_for(Scope::Ticket, true),
        argv(&["win-quick", "--fast"])
    );
    assert_eq!(
        all.command(Scope::Full),
        all.command_for(Scope::Full, cfg!(windows))
    );
}

#[test]
fn a_compat_table_is_read_on_its_own_and_falls_back_per_platform() {
    let path = Path::new(CONFIG_FILE);
    let only = "[compat]\ncommand = [\"oasdiff\", \"{base}:api.yaml\"]\n";
    let compat = parse_compat_config(only, path).unwrap().unwrap();
    for windows in [false, true] {
        assert_eq!(
            compat.command_for(windows),
            argv(&["oasdiff", "{base}:api.yaml"])
        );
    }
    assert_eq!(compat.command(), compat.command_for(cfg!(windows)));
    // The verified gates still refuse a file with only [compat].
    let error = config(only).unwrap_err();
    assert!(error.contains("has no `[verify] command`"), "{error}");

    let both = "[verify]\ncommand = [\"make\"]\n[compat]\ncommand = [\"diff\"]\nwindows-command = [\"win-diff\"]\n";
    let compat = parse_compat_config(both, path).unwrap().unwrap();
    assert_eq!(compat.command_for(false), argv(&["diff"]));
    assert_eq!(compat.command_for(true), argv(&["win-diff"]));
    assert_eq!(config(both).unwrap().command(Scope::Full), argv(&["make"]));

    for text in ["", "[verify]\ncommand = [\"make\"]\n"] {
        assert!(
            parse_compat_config(text, path).unwrap().is_none(),
            "{text:?}"
        );
    }
    let dir = tempfile::tempdir().unwrap();
    assert!(read_compat_config(dir.path()).unwrap().is_none());
}

#[test]
fn an_empty_compat_command_or_unknown_key_is_refused() {
    for (text, expected) in [
        ("[compat]\ncommand = []\n", "`[compat] command`"),
        (
            "[compat]\ncommand = [\"diff\"]\nwindows-command = [\"\"]\n",
            "`[compat] windows-command`",
        ),
        (
            "[compat]\ncommand = [\"diff\"]\ntimeout-minutes = 5\n",
            "timeout-minutes",
        ),
        ("[compat]\nwindows-command = [\"diff\"]\n", "command"),
    ] {
        let error = parse_compat_config(text, Path::new(CONFIG_FILE)).unwrap_err();
        assert!(error.contains(expected), "{text:?}: {error}");
    }
}

#[test]
fn timeout_is_read_in_minutes() {
    let config = config("[verify]\ncommand = [\"make\"]\ntimeout-minutes = 5\n").unwrap();
    assert_eq!(config.timeout(), Duration::from_secs(300));
}

#[test]
fn successful_command_writes_its_output_to_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("logs").join("verify.log");
    let outcome = run(
        &argv(&["git", "--version"]),
        dir.path(),
        &log,
        Duration::from_secs(60),
        &[],
    )
    .unwrap();
    assert!(outcome.success, "{outcome:?}");
    assert_eq!(outcome.exit_code, Some(0));
    assert!(!outcome.timed_out);
    let output = fs::read_to_string(&log).unwrap();
    assert!(output.contains("git version"), "{output}");
}

#[test]
fn the_command_gets_the_given_environment_variables() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("verify.log");
    let print = if cfg!(windows) {
        argv(&[
            "powershell",
            "-NoProfile",
            "-Command",
            "$env:JIDOKA_TEST_VALUE",
        ])
    } else {
        argv(&["sh", "-c", "printf '%s\\n' \"$JIDOKA_TEST_VALUE\""])
    };
    let outcome = run(
        &print,
        dir.path(),
        &log,
        Duration::from_secs(60),
        &[("JIDOKA_TEST_VALUE", "abc123")],
    )
    .unwrap();
    assert!(outcome.success, "{outcome:?}");
    let output = fs::read_to_string(&log).unwrap();
    assert!(output.contains("abc123"), "{output}");
}

#[test]
fn failing_command_reports_its_exit_code_and_stderr() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("verify.log");
    let outcome = run(
        &argv(&["git", "--no-such-option"]),
        dir.path(),
        &log,
        Duration::from_secs(60),
        &[],
    )
    .unwrap();
    assert!(!outcome.success, "{outcome:?}");
    assert!(!outcome.timed_out);
    assert!(
        outcome.exit_code.is_some_and(|code| code != 0),
        "{outcome:?}"
    );
    let output = fs::read_to_string(&log).unwrap();
    assert!(output.contains("no-such-option"), "{output}");
}

/// A program that runs far longer than the test's timeout, available on a plain Linux or Windows machine.
fn long_running_command() -> Vec<String> {
    if cfg!(windows) {
        argv(&[
            "powershell",
            "-NoProfile",
            "-Command",
            "Start-Sleep -Seconds 120",
        ])
    } else {
        argv(&["sleep", "120"])
    }
}

#[test]
fn command_running_past_the_timeout_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("verify.log");
    let outcome = run(
        &long_running_command(),
        dir.path(),
        &log,
        Duration::from_millis(200),
        &[],
    )
    .unwrap();
    assert!(outcome.timed_out, "{outcome:?}");
    assert!(!outcome.success);
    assert_eq!(outcome.exit_code, None);
    assert!(
        outcome.duration < Duration::from_secs(60),
        "the command was not stopped at the timeout: {outcome:?}"
    );
}

/// A command that starts a long-running grandchild, writes the grandchild's process ID to `pid_file` and
/// waits for it, like a verification script that runs a test runner.
fn command_with_grandchild(pid_file: &Path) -> Vec<String> {
    let pid_file = pid_file.display().to_string();
    if cfg!(windows) {
        let script = format!(
            "$p = Start-Process -FilePath ping.exe -ArgumentList '-n','121','127.0.0.1' -WindowStyle Hidden \
             -PassThru; Set-Content -LiteralPath '{pid_file}' -Value $p.Id; Wait-Process -Id $p.Id"
        );
        argv(&["powershell", "-NoProfile", "-Command", &script])
    } else {
        argv(&[
            "sh",
            "-c",
            "sleep 120 & echo $! > \"$1\"; wait",
            "sh",
            &pid_file,
        ])
    }
}

/// Whether process `pid` still runs. A Linux zombie, which has ended and only waits to be reaped, does not.
fn is_running(pid: u32) -> bool {
    if cfg!(windows) {
        let filter = format!("PID eq {pid}");
        // No panic here: this also runs while a failing test unwinds, in `Started::drop`.
        Command::new("tasklist")
            .args(["/FI", &filter, "/FO", "CSV", "/NH"])
            .output()
            .is_ok_and(|output| {
                String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\""))
            })
    } else {
        fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
            let state = stat.rsplit_once(')').map(|(_, rest)| rest.trim_start());
            !state.is_some_and(|state| state.starts_with(['Z', 'X']))
        })
    }
}

/// Polls `condition` until it holds or 30 seconds have passed, and returns whether it held.
fn eventually(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !condition() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
    true
}

/// A [`command_with_grandchild`] started by a test. Dropping it kills the command and the grandchild and
/// reaps the command, so a test that fails halfway leaves nothing running.
struct Started {
    child: Child,
    grandchild: u32,
}

impl Drop for Started {
    fn drop(&mut self) {
        // Both do nothing harmful once the test has waited for the command.
        let _ = self.child.kill();
        let _ = self.child.wait();
        if is_running(self.grandchild) {
            let pid = self.grandchild.to_string();
            let _ = if cfg!(windows) {
                Command::new("taskkill").args(["/F", "/PID", &pid]).status()
            } else {
                Command::new("kill").args(["-KILL", &pid]).status()
            };
        }
    }
}

/// Starts [`command_with_grandchild`] in `dir`, once the grandchild's process ID is known.
fn start_with_grandchild(dir: &Path) -> Started {
    let pid_file = dir.join("grandchild.pid");
    let command = command_with_grandchild(&pid_file);
    let mut child = start(
        &command[0],
        &command[1..],
        dir,
        &dir.join("verify.log"),
        &[],
    )
    .unwrap();
    let mut grandchild = None;
    eventually(|| {
        grandchild = fs::read_to_string(&pid_file)
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok());
        grandchild.is_some()
    });
    let Some(grandchild) = grandchild else {
        let _ = kill_tree(&mut child);
        let _ = child.wait();
        panic!("the command did not write its grandchild's process ID within 30s");
    };
    Started { child, grandchild }
}

/// Asserts that the grandchild `pid` stops within 30 seconds.
fn assert_stopped(pid: u32, after: &str) {
    assert!(
        eventually(|| !is_running(pid)),
        "the grandchild {pid} still runs 30s after {after}"
    );
}

#[test]
fn timeout_also_kills_the_programs_the_command_started() {
    let dir = tempfile::tempdir().unwrap();
    let mut started = start_with_grandchild(dir.path());

    // A zero timeout kills at once, as `run` does when the real timeout has passed.
    let ended = wait(&mut started.child, Duration::ZERO, &AtomicBool::new(false)).unwrap();
    assert!(
        matches!(ended, Ended::TimedOut),
        "the command was not killed: {ended:?}"
    );
    assert_stopped(started.grandchild, "the timeout");
}

#[test]
fn interrupt_kills_the_command_and_the_programs_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let mut started = start_with_grandchild(dir.path());

    // The flag is what the Ctrl-C handler sets; the test sets it instead of signalling its own process.
    let ended = wait(
        &mut started.child,
        Duration::from_secs(120),
        &AtomicBool::new(true),
    )
    .unwrap();
    assert!(
        matches!(ended, Ended::Interrupted),
        "the command was not stopped: {ended:?}"
    );
    assert_stopped(started.grandchild, "the interrupt");
}

#[test]
fn unknown_program_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let error = run(
        &argv(&["jidoka-no-such-program"]),
        dir.path(),
        &dir.path().join("verify.log"),
        Duration::from_secs(60),
        &[],
    )
    .unwrap_err();
    let RunError::Failed(message) = error else {
        panic!("expected a failure to start, got {error:?}");
    };
    assert!(message.contains("jidoka-no-such-program"), "{message}");
}

/// Windows starts only `.exe` files for a bare name, so the runner looks a `.cmd` launcher up on `PATH`.
#[cfg(windows)]
#[test]
fn bare_name_of_a_cmd_launcher_on_path_starts() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    fs::create_dir(&bin).unwrap();
    fs::write(
        bin.join("jidoka-fake-verify.cmd"),
        "@echo off\r\necho fake verify %1\r\nexit /b 3\r\n",
    )
    .unwrap();

    let program = resolve_program_in(
        "jidoka-fake-verify",
        dir.path(),
        Some(bin.clone().into_os_string()),
    );
    assert_eq!(
        program.parent(),
        Some(bin.as_path()),
        "{}",
        program.display()
    );
    let log = dir.path().join("verify.log");
    let outcome = run(
        &[program.display().to_string(), "quick".into()],
        dir.path(),
        &log,
        Duration::from_secs(60),
        &[],
    )
    .unwrap();
    assert_eq!(outcome.exit_code, Some(3), "{outcome:?}");
    let output = fs::read_to_string(&log).unwrap();
    assert!(output.contains("fake verify quick"), "{output}");
}

#[test]
fn log_tail_returns_the_last_lines() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("verify.log");
    fs::write(&log, "one\ntwo\r\nthree\nfour\n").unwrap();
    assert_eq!(log_tail(&log, 2).unwrap(), "three\nfour");
    assert_eq!(log_tail(&log, 10).unwrap(), "one\ntwo\nthree\nfour");
}
